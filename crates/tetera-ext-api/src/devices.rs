//! Device providers, and their registry: what a provider of a kind of device gives, which
//! is its kind, the role it fills, its settings' schema and panel, and a factory.
//!
//! A host's configuration names the kind that fills each role, as `sim-camera` for the
//! camera, with its settings. The host makes the devices in [`Role::ORDER`], the camera
//! last, so that a simulated camera finds the stage it images through among the devices
//! made before it.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//! use tetera_ext_api::devices::{DeviceDescriptor, DeviceProvider, Setup};
//! use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
//!
//! struct Stages {
//!     descriptor: DeviceDescriptor,
//!     settings: Settings,
//! }
//!
//! impl DeviceProvider for Stages {
//!     fn descriptor(&self) -> &DeviceDescriptor {
//!         &self.descriptor
//!     }
//!
//!     fn settings(&self) -> &Settings {
//!         &self.settings
//!     }
//!
//!     fn create(&self, setup: &Setup) -> Result<Device> {
//!         Ok(Device::Stage(Arc::new(FakeStage::new(setup.clock.clone(), Pace::Timed))))
//!     }
//! }
//!
//! let schema = SettingsSchema::new(1, serde_json::json!({"type": "object"}), serde_json::json!({}))?;
//! let descriptor = DeviceDescriptor::new("fake-stage", Role::Stage, "Fake stage", schema.clone())
//!     .blurb("A stage that moves on the clock, for tests.");
//! let stages: Arc<dyn DeviceProvider> = Arc::new(Stages { descriptor, settings: Settings::new(schema) });
//!
//! let mut registrar = Registrar::new();
//! let tests = About::new("org.example.tests", "Tests", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(tests, move |r| r.device(stages.clone())))?;
//!
//! let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
//! let made = Devices::new();
//! let setup = Setup::new(clock, Values::new(), &made);
//! let stage = registrar.devices().create("fake-stage", &setup)?;
//! assert_eq!(stage.role(), Role::Stage);
//! # Ok::<(), tetera_core::Error>(())
//! ```

use crate::registrar::{Registered, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_core::{Clock, Error, Result};
use tetera_ui_api::{OwnerId, Panel, Settings, SettingsSchema, Values};
use tetera_workflow_api::{Device, Devices, Role};

/// The longest a device's kind may be.
pub const MAX_KIND: usize = 48;

/// What a device provider is: its kind, the role its devices fill, its name and blurb for
/// people, and its settings, with the panel the app shows them in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct DeviceDescriptor {
    /// Its kind, which no other provider has: a lower-case letter, then lower-case
    /// letters, digits, `_` and `-`, as `sim-camera` or `basler`.
    pub kind: String,
    /// The role its devices fill.
    pub role: Role,
    /// Its name, for people: "Simulated camera".
    pub name: String,
    /// What it is, in a sentence or two.
    pub blurb: String,
    /// Its settings, as the host's configuration gives them: their version, schema and
    /// defaults.
    pub settings: SettingsSchema,
    /// How the app shows its devices' settings.
    pub panel: Panel,
}

impl DeviceDescriptor {
    /// The provider of `kind`, for `role`, named `name`, with `settings`: no blurb yet, and
    /// an empty panel.
    pub fn new(
        kind: impl Into<String>,
        role: Role,
        name: impl Into<String>,
        settings: SettingsSchema,
    ) -> Self {
        Self {
            kind: kind.into(),
            role,
            name: name.into(),
            blurb: String::new(),
            settings,
            panel: Panel::default(),
        }
    }

    /// The same, saying what it is.
    pub fn blurb(mut self, blurb: impl Into<String>) -> Self {
        self.blurb = blurb.into();
        self
    }

    /// The same, its devices' settings shown in `panel`.
    pub fn panel(mut self, panel: Panel) -> Self {
        self.panel = panel;
        self
    }

    /// The owner its devices' settings are kept for: `device.<kind>`, so that a kind's
    /// settings are never read as another's when the configuration names another kind for
    /// the role. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) if its kind isn't
    /// one.
    pub fn owner(&self) -> Result<OwnerId> {
        check_kind(&self.kind)?;
        OwnerId::new(&format!("device.{}", self.kind))
    }

    /// Everything wrong with it, each as `<field>: <why>`: a kind that isn't one, an empty
    /// name or blurb, and the panel's problems.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Err(e) = check_kind(&self.kind) {
            out.push(format!("kind: {}", e.message()));
        }
        if self.name.trim().is_empty() {
            out.push("name: it is empty".to_owned());
        }
        if self.blurb.trim().is_empty() {
            out.push("blurb: it is empty: say what the device is".to_owned());
        }
        for problem in self.panel.problems() {
            out.push(format!("panel: {problem}"));
        }
        out
    }

    /// Refuses it, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), if it has any
    /// problem: the error names every one, joined by `; `.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "device `{}`: {}",
            self.kind,
            problems.join("; ")
        )))
    }
}

/// What a device's factory is given: the clock its time comes from, its settings, and the
/// devices made before it.
///
/// It is made by [`Setup::new`], and its fields are read, never matched whole: so a 1.x may
/// give a factory more, as the host's buffers for a camera's frames, and every factory made
/// for 1.0 builds against it unchanged.
#[non_exhaustive]
pub struct Setup<'a> {
    /// The clock the device's time comes from.
    pub clock: Arc<dyn Clock>,
    /// Its settings, checked.
    pub settings: Values,
    /// The devices made before it, in [`Role::ORDER`].
    pub devices: &'a Devices,
}

impl<'a> Setup<'a> {
    /// What a factory is given: the `clock` the device's time comes from, its `settings`,
    /// checked, and the `devices` made before it.
    pub fn new(clock: Arc<dyn Clock>, settings: Values, devices: &'a Devices) -> Self {
        Self {
            clock,
            settings,
            devices,
        }
    }
}

/// A provider of one kind of device: a driver, or a simulator.
pub trait DeviceProvider: Send + Sync {
    /// What it is: the same each time it is asked.
    fn descriptor(&self) -> &DeviceDescriptor;

    /// How its settings are read: the schema its descriptor shows, with a migration from
    /// each older version, and their check.
    fn settings(&self) -> &Settings;

    /// A device of its kind, in its role, as `setup` says: opened, and ready for use.
    /// [`ErrorKind::Hardware`](tetera_core::ErrorKind) if the device can't be reached.
    fn create(&self, setup: &Setup) -> Result<Device>;
}

/// Whether `provider` may be registered: its descriptor passes [`DeviceDescriptor::check`],
/// its settings read by the schema its descriptor shows, there is a migration from each of
/// their older versions, and their values can be checked, as [`Settings::check_schema`]
/// says.
pub fn check(provider: &dyn DeviceProvider) -> Result<()> {
    let descriptor = provider.descriptor();
    descriptor.check()?;
    let settings = provider.settings();
    if settings.schema() != &descriptor.settings {
        return Err(Error::internal(format!(
            "device `{}`: its settings aren't read by the schema its descriptor shows",
            descriptor.kind
        )));
    }
    settings
        .check_migrations()
        .and_then(|()| settings.check_schema())
        .map_err(|e| e.context(format!("device `{}`", descriptor.kind)))
}

/// Whether `kind` may be a device's: a lower-case ASCII letter, then lower-case letters,
/// digits, `_` and `-`, at most [`MAX_KIND`] long.
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_kind(kind: &str) -> Result<()> {
    let good = kind.starts_with(|c: char| c.is_ascii_lowercase())
        && kind.len() <= MAX_KIND
        && (kind.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c));
    if good {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "`{kind}` isn't a device's kind: a lower-case letter, then lower-case letters, \
         digits, `_` and `-`, at most {MAX_KIND} of them"
    )))
}

/// The device providers, by kind.
pub type DeviceRegistry = Registry<Arc<dyn DeviceProvider>>;

impl Registry<Arc<dyn DeviceProvider>> {
    /// Every provider whose devices fill `role`, by kind.
    pub fn for_role(&self, role: Role) -> Vec<&Registered<Arc<dyn DeviceProvider>>> {
        (self.iter())
            .map(|(_, r)| r)
            .filter(|r| r.item.descriptor().role == role)
            .collect()
    }

    /// A device of `kind`, as `setup` says: [`ErrorKind::NotFound`](tetera_core::ErrorKind)
    /// if no provider has the kind, and [`ErrorKind::Internal`](tetera_core::ErrorKind) if
    /// its provider makes a device of another role than it says.
    pub fn create(&self, kind: &str, setup: &Setup) -> Result<Device> {
        let provider = (self.get(kind))
            .ok_or_else(|| Error::not_found(format!("no device `{kind}` is registered")))?;
        let role = provider.item.descriptor().role;
        let device = (provider.item.create(setup))
            .map_err(|e| e.context(format!("making a `{kind}` {role}")))?;
        if device.role() != role {
            return Err(Error::internal(format!(
                "device `{kind}` made a {}, where it provides a {role}",
                device.role()
            )));
        }
        Ok(device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_refused_for_what_they_are() {
        for good in ["sim-camera", "basler", "tucsen_dhyana", "a1"] {
            check_kind(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        for bad in [
            "",
            "Sim",
            "1cam",
            "sim.camera",
            "sim camera",
            &"a".repeat(MAX_KIND + 1),
        ] {
            assert!(check_kind(bad).is_err(), "{bad:?}");
        }
    }
}
