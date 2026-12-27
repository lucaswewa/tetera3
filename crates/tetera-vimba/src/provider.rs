//! The device provider `vimba` (ADR-0015, ADR-0025): its settings, its panel, and the
//! camera it opens through Vimba X, driven by `tetera-genicam`'s core.
//!
//! Vimba X is loaded and started as the first camera is made, not as the provider
//! registers, so a host that never asks for one never loads it; and the session is kept for
//! the provider's life, the host's, as Vimba X's release notes advise one session in a
//! process's life.

use crate::sdk::Vimba;
use crate::vimba::{Session, VimbaX};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_ext_api::prelude::*;
use tetera_ext_api::ui::{Group, Help, Input, TextField};
use tetera_genicam::{GenicamCamera, GenicamSdk};

/// The kind of device it provides.
pub const KIND: &str = "vimba";

/// The version of its settings.
pub const VERSION: u32 = 1;

/// The longest a setting's text may be: a path, or a camera's serial number or ID.
pub const MAX_TEXT: u32 = 1_024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An Allied Vision camera's settings: which camera, and the transport layers Vimba X
/// starts with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct VimbaSettings {
    /// The camera: its serial number, or Vimba X's ID for it, such as `DEV_Cam1`; the
    /// first camera Vimba X finds, if empty.
    #[schemars(length(max = 1024))]
    pub serial: String,
    /// The transport layers Vimba X starts with, in place of those `VmbC.xml` names: a
    /// `.cti` file, or a folder of them, such as the Camera Simulator TL's own file, to
    /// find its cameras alone. `VmbC.xml`'s, if empty.
    #[schemars(length(max = 1024))]
    pub transport_layers: String,
}

impl VimbaSettings {
    /// The camera named, if one is.
    pub fn serial(&self) -> Option<&str> {
        Some(self.serial.trim()).filter(|serial| !serial.is_empty())
    }

    /// The transport layers named, if any are.
    pub fn transport_layers(&self) -> Option<PathBuf> {
        let path = self.transport_layers.trim();
        (!path.is_empty()).then(|| PathBuf::from(path))
    }
}

/// Where the provider's cameras come from: Vimba X, or a test's own.
type Source = Box<dyn Fn(Option<&Path>) -> Result<Arc<dyn GenicamSdk>> + Send + Sync>;

/// The provider of Allied Vision cameras, through Vimba X.
pub struct VimbaCameras {
    descriptor: DeviceDescriptor,
    settings: Settings,
    source: Source,
}

impl VimbaCameras {
    /// The provider, its settings read as [`VimbaSettings`]. It loads nothing until it
    /// makes a camera: then Vimba X is found and started, as this process's environment
    /// says ([`VimbaX::load`]).
    pub fn new() -> Result<Self> {
        let started: Mutex<Option<Arc<Session>>> = Mutex::new(None);
        Self::with_source(Box::new(move |transport| {
            let mut started = lock(&started);
            let session = match started.as_ref() {
                Some(session) if session.transport() == transport => session.clone(),
                _ => {
                    // The session it holds goes first: Vimba X starts once a process.
                    *started = None;
                    let session = VimbaX::load()?.start(transport)?;
                    *started = Some(session.clone());
                    session
                }
            };
            Ok(Arc::new(Vimba::new(session)))
        }))
    }

    /// The provider, its cameras from `source`, given the transport layers named.
    pub(crate) fn with_source(source: Source) -> Result<Self> {
        let settings = Settings::typed::<VimbaSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Camera,
            "Allied Vision camera (Vimba X)",
            settings.schema().clone(),
        )
        .blurb(
            "An Allied Vision camera, or one of Vimba X's simulated cameras, through Allied \
             Vision's Vimba X SDK: USB3 Vision, GigE Vision and MIPI CSI-2 cameras, found \
             by the transport layers Vimba X loads.",
        )
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            source,
        })
    }
}

/// Its settings' panel.
fn panel() -> Panel {
    Panel::new(vec![
        Group::section(
            "Camera",
            vec![
                TextField::new("serial", "Serial number or ID")
                    .max_length(MAX_TEXT)
                    .help(
                        "The camera's serial number, or Vimba X's ID for it, such as \
                         DEV_Cam1. Empty: the first camera Vimba X finds.",
                    )
                    .into(),
                TextField::new("transport_layers", "Transport layers")
                    .max_length(MAX_TEXT)
                    .help(
                        "A transport layer's .cti file, or a folder of them, that Vimba X \
                         starts with in place of those VmbC.xml names. Empty: VmbC.xml's.",
                    )
                    .into(),
                Help::new(
                    "Vimba X starts once while the service runs: a change to its transport \
                     layers takes effect once no camera holds it, and the service may need to \
                     start again. Vimba X's Camera Simulator TL gives three simulated cameras, \
                     DEV_Cam1 to DEV_Cam3, with no gain, binning or automatic settings.",
                )
                .into(),
            ],
        )
        .into(),
    ])
}

impl DeviceProvider for VimbaCameras {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The camera the settings name, or the first Vimba X finds, opened and set to the HAL's
    /// default configuration. Vimba X not installed is
    /// [`ErrorKind::NotFound`](tetera_core::ErrorKind::NotFound), saying where it was
    /// looked for; no such camera too; a camera this process holds is `Busy`.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: VimbaSettings = parse(setup.settings.clone())?;
        let transport = settings.transport_layers();
        let sdk = (self.source)(transport.as_deref())?;
        let camera = GenicamCamera::open(sdk, settings.serial(), setup.clock.clone())?;
        Ok(Device::Camera(Arc::new(camera)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Rig;
    use tetera_ext_api::devices;
    use tetera_ext_api::serde_json::{Value, json};
    use tetera_genicam::fake::{FakeSdk, Shape};

    /// The settings `value`, an object, as a store gives them.
    fn values(value: Value) -> Values {
        match value {
            Value::Object(values) => values,
            other => panic!("not an object: {other}"),
        }
    }

    /// The provider, its cameras the fake's, and the transport layers it was asked for.
    fn provider(rig: &Rig) -> (VimbaCameras, Arc<Mutex<Vec<Option<PathBuf>>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (session, told) = (rig.session().clone(), asked.clone());
        let source: Source = Box::new(move |transport| {
            lock(&told).push(transport.map(Path::to_path_buf));
            Ok(Arc::new(Vimba::new(session.clone())))
        });
        (VimbaCameras::with_source(source).unwrap(), asked)
    }

    fn make(provider: &VimbaCameras, clock: &Arc<dyn Clock>, settings: Value) -> Result<Device> {
        let devices = Devices::new();
        provider.create(&Setup {
            clock: clock.clone(),
            settings: values(settings),
            devices: &devices,
        })
    }

    #[test]
    fn the_provider_keeps_the_rules_for_devices_and_registers_as_vimba() {
        let provider = VimbaCameras::new().unwrap();
        devices::check(&provider).unwrap();
        let d = provider.descriptor();
        assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Camera));
        assert_eq!(d.settings.version, VERSION);
        let mut registrar = Registrar::new();
        let about = About::new("tetera.vimba", "tetera-vimba", Version::new(0, 1, 0));
        (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
        assert!(registrar.devices().get(KIND).is_some());
    }

    #[test]
    fn its_settings_default_to_the_first_camera_and_vmbcs_transport_layers() {
        let provider = VimbaCameras::new().unwrap();
        let defaults = provider.settings().schema().defaults.clone();
        let read: VimbaSettings = parse(defaults).unwrap();
        assert_eq!(read, VimbaSettings::default());
        assert_eq!((read.serial(), read.transport_layers()), (None, None));
        let named: VimbaSettings = parse(values(json!({
            "serial": " DEV_Cam2 ",
            "transport_layers": r"C:\Sim\VimbaCameraSimulatorTL.cti",
        })))
        .unwrap();
        assert_eq!(named.serial(), Some("DEV_Cam2"));
        assert_eq!(
            named.transport_layers(),
            Some(PathBuf::from(r"C:\Sim\VimbaCameraSimulatorTL.cti"))
        );
        let unknown = parse::<VimbaSettings>(values(json!({"gain": 2})));
        assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn it_opens_the_camera_named_or_the_first_through_the_transport_layers_named() {
        let rig = Rig::new();
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let (first, second) = (
            FakeSdk::new(clock.clone(), Shape::Vimba),
            FakeSdk::new(clock.clone(), Shape::Vimba),
        );
        rig.plug(&first);
        rig.plug(&second);
        let (provider, asked) = provider(&rig);
        let Device::Camera(camera) = make(&provider, &clock, json!({})).unwrap() else {
            panic!("a camera")
        };
        assert_eq!(
            camera.capabilities().serial.as_deref(),
            Some(first.serial())
        );
        let settings = json!({"serial": second.info().id, "transport_layers": r"C:\Sim"});
        let Device::Camera(named) = make(&provider, &clock, settings).unwrap() else {
            panic!("a camera")
        };
        assert_eq!(
            named.capabilities().serial.as_deref(),
            Some(second.serial())
        );
        assert_eq!(
            *lock(&asked),
            [None, Some(PathBuf::from(r"C:\Sim"))],
            "the transport layers named are asked for"
        );
        let missing = make(&provider, &clock, json!({"serial": "DEV_Nothing"}));
        assert_eq!(missing.unwrap_err().kind(), ErrorKind::NotFound);
        let again = make(&provider, &clock, json!({"serial": first.serial()}));
        assert_eq!(again.unwrap_err().kind(), ErrorKind::Busy, "held already");
    }
}
