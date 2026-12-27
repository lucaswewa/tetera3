//! The device provider `pylon` (ADR-0015, ADR-0025): its settings, which camera, by its
//! serial number or the first pylon finds, and of which device class; its panel; and the
//! camera it opens, which `tetera-genicam`'s core drives.

use crate::pylon::{EMULATOR_CLASS, Pylon};
use crate::sdk::PylonSdk;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_ext_api::prelude::*;
use tetera_ext_api::ui::{Group, Input, Select, TextField};
use tetera_genicam::{GenicamCamera, GenicamSdk};

/// The kind of device it provides.
pub const KIND: &str = "pylon";

/// The version of its settings.
pub const VERSION: u32 = 1;

/// The device classes pylon lists its cameras in that the panel offers, each with its name
/// for people: any, Basler's USB3 Vision and GigE Vision cameras, and the emulator's.
pub const CLASSES: [(&str, &str); 4] = [
    ("Any", ""),
    ("USB3 Vision", "BaslerUsb"),
    ("GigE Vision", "BaslerGigE"),
    ("pylon's camera emulator", EMULATOR_CLASS),
];

/// Which camera pylon opens.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PylonSettings {
    /// The camera's serial number, as pylon lists it: the first camera pylon finds, if
    /// empty.
    pub serial: String,
    /// The device class to keep to, as pylon lists its cameras: `BaslerUsb`, `BaslerGigE`,
    /// or `BaslerCamEmu`, its emulator's; any, if empty.
    pub device_class: String,
}

impl PylonSettings {
    /// The serial number it names, if it names one.
    pub fn serial(&self) -> Option<&str> {
        let serial = self.serial.trim();
        (!serial.is_empty()).then_some(serial)
    }

    /// The device class it keeps to, if it keeps to one.
    pub fn device_class(&self) -> Option<&str> {
        let class = self.device_class.trim();
        (!class.is_empty()).then_some(class)
    }

    /// Whether the camera it names may be the emulator's.
    fn may_be_emulated(&self) -> bool {
        self.device_class()
            .is_none_or(|class| class == EMULATOR_CLASS)
    }
}

/// What the provider opens its cameras through: pylon, or another SDK in its place.
pub trait PylonSource: Send + Sync {
    /// The SDK, started, that `settings` name a camera of, its cameras' waits on `clock`.
    fn sdk(&self, settings: &PylonSettings, clock: &Arc<dyn Clock>) -> Result<Arc<dyn GenicamSdk>>;

    /// Why the SDK finds no camera, where it can say: pylon's emulator, off.
    fn why_none(&self) -> Option<String> {
        None
    }
}

/// pylon itself, loaded once in this process.
struct Basler;

impl PylonSource for Basler {
    fn sdk(&self, settings: &PylonSettings, clock: &Arc<dyn Clock>) -> Result<Arc<dyn GenicamSdk>> {
        let sdk = PylonSdk::start()?.on(clock.clone());
        Ok(Arc::new(match settings.device_class() {
            Some(class) => sdk.only(class),
            None => sdk,
        }))
    }

    fn why_none(&self) -> Option<String> {
        let off = Pylon::load().ok()?.emulator().err()?;
        Some(off.to_string())
    }
}

/// The provider of Basler's cameras through pylon.
pub struct Pylons {
    descriptor: DeviceDescriptor,
    settings: Settings,
    source: Box<dyn PylonSource>,
}

impl Pylons {
    /// The provider, opening its cameras through pylon, its settings read as
    /// [`PylonSettings`]. pylon isn't loaded until a camera is opened.
    pub fn new() -> Result<Self> {
        Self::with(Basler)
    }

    /// The same, opening its cameras through `source`, such as `tetera-genicam`'s fake.
    pub fn with(source: impl PylonSource + 'static) -> Result<Self> {
        let settings = Settings::typed::<PylonSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Camera,
            "Basler camera",
            settings.schema().clone(),
        )
        .blurb(
            "A Basler camera, USB3 Vision or GigE Vision, through Basler's pylon: \
                     the one its serial number names, or the first pylon finds. pylon's \
                     camera emulator stands in for one where PYLON_CAMEMU says.",
        )
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            source: Box::new(source),
        })
    }
}

/// Its settings' panel.
fn panel() -> Panel {
    Panel::new(vec![
        Group::section(
            "Camera",
            vec![
                TextField::new("serial", "Serial number")
                    .help(
                        "As pylon lists it, and as examples/list.rs prints it; the first \
                         camera pylon finds, if empty.",
                    )
                    .into(),
                Select::new("device_class", "Kind of camera", CLASSES)
                    .help("The cameras pylon may open, by how they connect.")
                    .into(),
            ],
        )
        .into(),
    ])
}

/// `error`, from opening a camera, saying why pylon found none where `why_none` knows:
/// its emulator off, when the camera may be the emulator's.
fn explain(
    error: Error,
    settings: &PylonSettings,
    why_none: impl FnOnce() -> Option<String>,
) -> Error {
    if error.kind() != ErrorKind::NotFound || !settings.may_be_emulated() {
        return error;
    }
    match why_none() {
        Some(why) => Error::not_found(format!("{error}; {why}")),
        None => error,
    }
}

impl DeviceProvider for Pylons {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The camera the settings name, opened through pylon, set to the HAL's default
    /// configuration: [`ErrorKind::NotFound`] if pylon finds none, saying how to turn its
    /// emulator on where that's why; `Busy` if this process has it open already.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: PylonSettings = parse(setup.settings.clone())?;
        let sdk = self.source.sdk(&settings, &setup.clock)?;
        let camera = GenicamCamera::open(sdk, settings.serial(), setup.clock.clone())
            .map_err(|e| explain(e, &settings, || self.source.why_none()))?;
        Ok(Device::Camera(Arc::new(camera)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::devices;
    use tetera_ext_api::serde_json::{Value, json};

    fn values(value: Value) -> Values {
        match value {
            Value::Object(values) => values,
            other => panic!("not an object: {other}"),
        }
    }

    #[test]
    fn the_provider_keeps_the_rules_for_devices_and_registers_as_pylon() {
        let provider = Pylons::new().unwrap();
        devices::check(&provider).unwrap();
        let d = provider.descriptor();
        assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Camera));
        assert_eq!(d.settings.version, VERSION);
        let mut registrar = Registrar::new();
        let about = About::new("tetera.pylon", "tetera-pylon", Version::new(0, 1, 0));
        (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
        assert!(registrar.devices().get(KIND).is_some());
    }

    #[test]
    fn its_settings_default_to_the_first_camera_of_any_class_and_read_back() {
        let provider = Pylons::new().unwrap();
        let defaults = provider.settings().schema().defaults.clone();
        let read: PylonSettings = parse(defaults).unwrap();
        assert_eq!(read, PylonSettings::default());
        assert_eq!((read.serial(), read.device_class()), (None, None));
        let some = values(json!({"serial": " 0815-0000 ", "device_class": "BaslerCamEmu"}));
        let read: PylonSettings = parse(some).unwrap();
        assert_eq!(read.serial(), Some("0815-0000"));
        assert_eq!(read.device_class(), Some(EMULATOR_CLASS));
        let unknown = parse::<PylonSettings>(values(json!({"camera": "first"})));
        assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn its_panel_offers_every_class_the_settings_take() {
        let panel = serde_json_value(&panel());
        let text = panel.to_string();
        for (_, class) in CLASSES {
            assert!(
                text.contains(&format!("\"value\":\"{class}\"")),
                "{class}: {text}"
            );
        }
        assert!(text.contains("\"serial\""), "{text}");
    }

    fn serde_json_value(panel: &Panel) -> Value {
        tetera_ext_api::serde_json::to_value(panel).unwrap()
    }

    #[test]
    fn a_camera_not_found_says_the_emulator_is_off_where_it_may_be_the_emulators() {
        let off = || Some("pylon's simulated cameras are off: PYLON_CAMEMU isn't set".to_owned());
        let none = || Error::not_found("pylon finds no camera");
        let any = PylonSettings::default();
        let said = explain(none(), &any, off).to_string();
        assert_eq!(
            said,
            "pylon finds no camera; pylon's simulated cameras are off: PYLON_CAMEMU isn't set"
        );
        let emulated = PylonSettings {
            device_class: EMULATOR_CLASS.into(),
            ..PylonSettings::default()
        };
        let e = explain(none(), &emulated, off);
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.message().contains("PYLON_CAMEMU"), "{e}");
        // A real camera's class, an emulator that's on, or another error: as it was.
        let usb = PylonSettings {
            device_class: "BaslerUsb".into(),
            ..PylonSettings::default()
        };
        assert_eq!(
            explain(none(), &usb, off).message(),
            "pylon finds no camera"
        );
        assert_eq!(
            explain(none(), &any, || None).message(),
            "pylon finds no camera"
        );
        let busy = explain(Error::busy("open already"), &any, off);
        assert_eq!(
            (busy.kind(), busy.message()),
            (ErrorKind::Busy, "open already")
        );
    }
}
