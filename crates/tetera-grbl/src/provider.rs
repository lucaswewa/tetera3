//! The device provider `grbl` (ADR-0015, ADR-0026): where the controller is, a serial port or
//! a host and port, its panel, and the stage it opens there on the instrument's clock.

use crate::KIND;
use crate::link::Address;
use crate::stage::{GrblStage, StageOptions};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_ext_api::prelude::*;
use tetera_ext_api::ui::{Group, Help, Input, Integer, TextField};

/// The version of its settings.
pub const VERSION: u32 = 1;

/// The longest a serial port's name or a host's may be.
pub const MAX_TEXT: u32 = 255;

/// The TCP port it connects to unless told: grblHAL's Telnet port, as its network builds
/// default to.
pub const TELNET: u16 = 23;

/// Where the grblHAL controller is: a serial port, by its name, or else a TCP port on a host,
/// such as grblHAL's simulator's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GrblSettings {
    /// The serial port, such as `COM3`: TCP to `host` and `port`, if empty.
    #[schemars(length(max = 255))]
    pub serial: String,
    /// The serial port's baud rate: grblHAL's USB serial ignores it, and a UART takes
    /// 115,200.
    #[schemars(range(min = 1))]
    pub baud: u32,
    /// The host, by its name or address, for TCP: this computer's, for grblHAL's simulator
    /// here.
    #[schemars(length(max = 255))]
    pub host: String,
    /// The TCP port on it: the simulator's, as it was started with `-p`, or a network
    /// build's, 23 unless set.
    #[schemars(range(min = 1))]
    pub port: u16,
}

impl Default for GrblSettings {
    /// TCP to port 23 on this computer.
    fn default() -> Self {
        Self {
            serial: String::new(),
            baud: Address::BAUD,
            host: "127.0.0.1".into(),
            port: TELNET,
        }
    }
}

impl GrblSettings {
    /// Where they say the controller is: [`ErrorKind::InvalidArgument`] if nowhere it can be.
    pub fn address(&self) -> Result<Address> {
        let refused = |why: &str| {
            Err(Error::invalid_argument(format!(
                "the grblHAL stage's settings: {why}"
            )))
        };
        let serial = self.serial.trim();
        if !serial.is_empty() {
            if self.baud == 0 {
                return refused("a baud rate of 0");
            }
            return Ok(Address::Serial {
                name: serial.into(),
                baud: self.baud,
            });
        }
        let host = self.host.trim();
        if host.is_empty() {
            return refused("no serial port, and no host for TCP");
        }
        if self.port == 0 {
            return refused("TCP port 0");
        }
        Ok(Address::Tcp {
            host: host.into(),
            port: self.port,
        })
    }
}

/// The provider of grblHAL stages.
pub struct GrblStages {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl GrblStages {
    /// The provider, its settings read as [`GrblSettings`].
    pub fn new() -> Result<Self> {
        let settings = Settings::typed::<GrblSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Stage,
            "grblHAL stage",
            settings.schema().clone(),
        )
        .blurb(
            "A stage on a grblHAL controller, over USB serial or TCP: grblHAL's own \
             simulator, or a network build. Its travel, speeds, acceleration and homing are \
             the controller's settings.",
        )
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

/// Its settings' panel.
fn panel() -> Panel {
    Panel::new(vec![
        Group::section(
            "Controller",
            vec![
                TextField::new("serial", "Serial port")
                    .max_length(MAX_TEXT)
                    .help("The controller's serial port, such as COM3. Empty: TCP, below.")
                    .into(),
                Integer::new("baud", "Baud rate")
                    .range(1, 4_000_000)
                    .help("grblHAL's USB serial ignores it; a UART takes 115200.")
                    .into(),
                TextField::new("host", "Host")
                    .max_length(MAX_TEXT)
                    .help(
                        "For TCP: the host's name or address; 127.0.0.1 for grblHAL's \
                         simulator on this computer.",
                    )
                    .into(),
                Integer::new("port", "TCP port")
                    .range(1, 65_535)
                    .help(
                        "For TCP: the port the simulator was started on, with -p, or a \
                         network build's, 23 by default.",
                    )
                    .into(),
                Help::new(
                    "The stage reads its travel, speeds, acceleration and homing from the \
                     controller's settings as it connects: change them on the controller, \
                     then connect again. A stage that connects again after its link was lost \
                     is in alarm until it is homed, as it can't vouch for where it is.",
                )
                .into(),
            ],
        )
        .into(),
    ])
}

impl DeviceProvider for GrblStages {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The stage at the address its settings give, on the instrument's clock: connected,
    /// greeted, and its capabilities read from the controller, which takes a moment, or the
    /// error that stopped it. Once open, it connects again by itself whenever its link is
    /// lost.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: GrblSettings = parse(setup.settings.clone())?;
        let address = settings.address()?;
        let stage = GrblStage::connect(address, setup.clock.clone(), StageOptions::default())?;
        Ok(Device::Stage(Arc::new(stage)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::devices;
    use tetera_ext_api::serde_json::{Value, json};

    /// The settings `value`, an object, as a store gives them.
    fn values(value: Value) -> Values {
        match value {
            Value::Object(values) => values,
            other => panic!("not an object: {other}"),
        }
    }

    #[test]
    fn the_provider_keeps_the_rules_for_devices_and_registers_as_grbl() {
        let provider = GrblStages::new().unwrap();
        devices::check(&provider).unwrap();
        let d = provider.descriptor();
        assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Stage));
        assert_eq!(d.settings.version, VERSION);
        let mut registrar = Registrar::new();
        let about = About::new("tetera.grbl", "grblHAL stage", Version::new(0, 1, 0));
        (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
        assert!(registrar.devices().get(KIND).is_some());
    }

    #[test]
    fn its_settings_default_to_tcp_on_this_computer_and_read_back() {
        let provider = GrblStages::new().unwrap();
        let defaults = provider.settings().schema().defaults.clone();
        let read: GrblSettings = parse(defaults).unwrap();
        assert_eq!(read, GrblSettings::default());
        let tcp = Address::Tcp {
            host: "127.0.0.1".into(),
            port: 23,
        };
        assert_eq!(read.address().unwrap(), tcp);
        let simulator: GrblSettings = parse(values(json!({"port": 49_152}))).unwrap();
        let at = Address::Tcp {
            host: "127.0.0.1".into(),
            port: 49_152,
        };
        assert_eq!(simulator.address().unwrap(), at);
        let serial: GrblSettings = parse(values(json!({"serial": " COM3 "}))).unwrap();
        let com3 = Address::Serial {
            name: "COM3".into(),
            baud: 115_200,
        };
        assert_eq!(serial.address().unwrap(), com3);
        let unknown = parse::<GrblSettings>(values(json!({"speed": 1})));
        assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn settings_that_name_nowhere_are_refused() {
        let nowhere = GrblSettings {
            host: " ".into(),
            ..GrblSettings::default()
        };
        for (settings, said) in [
            (nowhere, "no serial port, and no host for TCP"),
            (
                GrblSettings {
                    port: 0,
                    ..GrblSettings::default()
                },
                "TCP port 0",
            ),
            (
                GrblSettings {
                    serial: "COM3".into(),
                    baud: 0,
                    ..GrblSettings::default()
                },
                "a baud rate of 0",
            ),
        ] {
            let e = settings.address().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert_eq!(e.message(), format!("the grblHAL stage's settings: {said}"));
        }
        // And the provider makes no stage of them, trying nothing.
        let provider = GrblStages::new().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let settings = values(json!({"host": ""}));
        let Err(e) = provider.create(&Setup::new(clock, settings, &Devices::new())) else {
            panic!("a stage of settings that name nowhere");
        };
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    }
}
