//! The `camera` Thing (ADR-0021), over the host's [`Camera`], whatever camera it is: Tetera's
//! camera Thing's exposure, gain and mode, on the HAL's configuration, and microscope's
//! `manual_camera_settings`, the panel the Settings tab draws.
//!
//! - **`exposure`, `gain` and `mode`** are read from the configuration the camera applied,
//!   and written through it, taking the instrument lock: a value it rounds reads back
//!   rounded, and one it refuses is a 422. A mode is one of its capabilities' modes; it
//!   keeps the pixel format where the mode gives it, takes the mode's first otherwise, reads
//!   out the whole mode, and takes the exposure nearest the one it had. While the camera
//!   streams, a change of mode is busy, a 409: the acquisition owns the stream (P1.15).
//! - **`config`** is the configuration the camera applied, whole: its mode, format, binning,
//!   region, exposure, gain, white balance, frame rate and trigger, as `configured` last
//!   told it. A client reads it as it starts, and follows `configured` after; a record kept
//!   with the camera's setup is checked against it (ADR-0039).
//! - **`manual_camera_settings`** is a panel of the exposure, the gain and the mode, the
//!   camera's vendor features, and its provider's panel, each element bound to what isn't
//!   served marked broken, as `settings_ui` is the provider's alone.
//! - **Each vendor feature is a property,** named as the camera names it, and so is each of
//!   its provider's settings ([`extra`](crate::extra)). Setting a feature takes the
//!   instrument lock.
//! - **`configured`** tells each configuration the camera applies, and **`feature_set`**
//!   each vendor feature set, so that the app reads its properties again.

use crate::device::{self, Affordances, Provider};
use crate::extra::{self, Claimed, Extended, Made, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::{Arc, Weak};
use std::time::Duration;
use teta_wot::prelude::{
    Event, EventSpec, FromConfig, FunctionalProperty, PropertyError, Server, Thing, ThingCtx,
    ThingDefinition,
};
use tetera_api_core::forward::Forwarder;
use tetera_api_core::{Host, error, lock, names, units};
use tetera_core::{Error, Result};
use tetera_ext_api::job::{Claim, InstrumentLock, LockGuard};
use tetera_ext_api::ui::{
    Element, Group, Help, Input, Integer, Number, Panel, ReadOnly, Select, TextField, Toggle,
};
use tetera_ext_api::workflow::Role;
use tetera_hal::{Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FeatureKind};

/// The property of the panel the Settings tab draws, as microscope named it.
const MANUAL: &str = "manual_camera_settings";

/// Its properties, as its definition gives them.
const PROPERTIES: &[&str] = &[
    "exposure",
    "gain",
    "mode",
    "config",
    "capabilities",
    names::SETTINGS_UI,
    MANUAL,
];

/// Its events, as its definition gives them.
const EVENTS: &[&str] = &["configured", "feature_set"];

/// A vendor feature, as it was set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub(crate) struct FeatureValue {
    /// The feature's name, as the camera knows it: GenICam's, for a GenICam camera.
    pub(crate) name: String,
    /// Its value now.
    pub(crate) value: Value,
}

/// The camera, served as a Thing.
pub(crate) struct CameraThing {
    /// The camera, asked each time what it can do, as setting a vendor feature can change it
    /// (ADR-0038).
    camera: Arc<dyn Camera>,
    lock: Arc<dyn InstrumentLock>,
    provider: Option<Provider>,
    affordances: Affordances,
    configured: Event<CameraConfig>,
    feature_set: Event<FeatureValue>,
    forwarder: Forwarder,
}

impl CameraThing {
    /// The Thing of `host`'s camera, `camera`, with its provider's settings and its vendor
    /// features, as the properties its definition is to have.
    pub(crate) fn new(host: &Host, camera: Arc<dyn Camera>) -> Made<Self> {
        let provider = Provider::of(host, Role::Camera);
        let mut taken = extra::taken(&[PROPERTIES, EVENTS]);
        let mut extras = extra::settings(names::CAMERA, provider.as_ref(), &mut taken);
        extras.extend(extra::features(
            names::CAMERA,
            &camera.features(),
            &mut taken,
        ));
        let thing = Self {
            camera,
            lock: host.jobs().lock(),
            provider,
            affordances: Affordances::new(names::CAMERA, PROPERTIES, &[]).with(&extras),
            configured: Event::new(),
            feature_set: Event::new(),
            forwarder: Forwarder::new(),
        };
        Made::new(thing, extras)
    }

    /// The provider's panel: an empty one, for a camera no provider made.
    fn panel(&self) -> Panel {
        (self.provider.as_ref()).map_or_else(Panel::default, |p| p.panel.clone())
    }

    /// The exposure, in ms.
    fn exposure_ms(&self) -> f64 {
        self.camera.config().exposure.as_secs_f64() * 1e3
    }

    /// The instrument lock, taken to set the camera's `what` to `value`: busy, a 409, while
    /// another holds it.
    fn hold(&self, what: &str, value: &Value) -> std::result::Result<LockGuard, PropertyError> {
        let title = format!("Setting the camera's {what}");
        let claim = Claim::action(format!("camera.{what}"), title, "app");
        lock::take(&*self.lock, &claim).map_err(|e| error::property(e, Some(value)))
    }

    /// Changes the camera's `what` to `value`, as `change` changes its configuration, taking
    /// the instrument lock for it.
    fn reconfigure(
        &self,
        what: &str,
        value: &Value,
        change: impl FnOnce(&mut CameraConfig, &CameraCapabilities) -> Result<()>,
    ) -> std::result::Result<(), PropertyError> {
        let refused = |e: Error| error::property(e, Some(value));
        let _held = self.hold(what, value)?;
        let mut config = self.camera.config();
        change(&mut config, &self.camera.capabilities()).map_err(refused)?;
        self.camera.configure(&config).map_err(refused)
    }

    fn set_exposure(&self, ms: f64) -> std::result::Result<(), PropertyError> {
        self.reconfigure("exposure", &json!(ms), |config, _| {
            config.exposure = Duration::try_from_secs_f64(ms / 1e3)
                .map_err(|_| Error::invalid_argument(format!("{ms} ms isn't an exposure")))?;
            Ok(())
        })
    }

    fn set_gain(&self, gain: Option<f64>) -> std::result::Result<(), PropertyError> {
        self.reconfigure("gain", &json!(gain), |config, caps| {
            match (&caps.gain, gain) {
                (None, Some(_)) => return Err(Error::invalid_argument("the camera has no gain")),
                (Some(_), None) => {
                    return Err(Error::invalid_argument(
                        "the camera has a gain: give it one",
                    ));
                }
                _ => {}
            }
            config.gain = gain;
            Ok(())
        })
    }

    fn set_mode(&self, id: u32) -> std::result::Result<(), PropertyError> {
        self.reconfigure("mode", &json!(id), |config, caps| {
            let mode = caps.mode(id)?;
            let format = (mode.format(config.format).or_else(|| mode.formats.first()))
                .ok_or_else(|| Error::invalid_argument(format!("mode {id} gives no format")))?;
            config.mode = id;
            config.format = format.format;
            config.roi = None;
            config.exposure = format.nearest_exposure(config.exposure);
            Ok(())
        })
    }

    /// Sets the vendor feature `name` to `value`, taking the instrument lock for it.
    fn set_feature(&self, name: &str, value: &Value) -> std::result::Result<(), PropertyError> {
        let _held = self.hold(name, value)?;
        (self.camera.set_feature(name, value)).map_err(|e| error::property(e, Some(value)))
    }

    /// The panel the Settings tab draws: the exposure, the gain and the mode, the vendor
    /// features, and the provider's panel, as they are now.
    fn manual(&self) -> Panel {
        let (caps, config) = (self.camera.capabilities(), self.camera.config());
        let mut camera: Vec<Element> = Vec::new();
        if let Some(format) = caps.mode_format(&config) {
            let exposures = &format.exposure_ms;
            let mut exposure = Number::new("exposure", "Exposure")
                .unit(units::MS)
                .range(exposures.span.min, exposures.span.max);
            if let Some(step) = exposures.step {
                exposure = exposure.step(step);
            }
            camera.push(exposure.help("How long each frame is exposed.").into());
        }
        if let Some(gains) = &caps.gain {
            let mut gain = Number::new("gain", "Gain").range(gains.span.min, gains.span.max);
            if let Some(step) = gains.step {
                gain = gain.step(step);
            }
            camera.push(gain.help("The gain, as a factor: 1 is none.").into());
        }
        if !caps.modes.is_empty() {
            let modes = (caps.modes.iter()).map(|m| (m.name.as_str(), m.id));
            let mode = Select::new("mode", "Mode", modes);
            camera.push(mode.help("How the sensor is read out.").into());
        }
        let mut elements: Vec<Element> = Vec::new();
        if !camera.is_empty() {
            elements.push(Group::section("Camera", camera).into());
        }
        let features: Vec<Element> = self.camera.features().iter().map(feature).collect();
        if !features.is_empty() {
            elements.push(Group::section("Vendor features", features).into());
        }
        if let Some(provider) = &self.provider
            && !provider.panel.elements.is_empty()
        {
            let said = provided(&provider.name, &provider.kind);
            elements.push(Help::new(said.as_str()).into());
            elements.extend(provider.panel.elements.iter().cloned());
        }
        Panel::new(elements)
    }

    /// What the camera told.
    fn told(&self, event: CameraEvent) {
        match event {
            CameraEvent::Configured { config } | CameraEvent::Settled { config } => {
                self.configured.emit(config);
            }
            CameraEvent::FeatureSet { name, value } => {
                self.feature_set.emit(FeatureValue { name, value });
            }
            CameraEvent::Disconnected { message, .. } => {
                tracing::warn!("the camera has gone: {message}");
            }
            CameraEvent::Reconnected { .. } => tracing::info!("the camera is back"),
            CameraEvent::Error { kind, message } => {
                tracing::warn!("the camera failed: {}: {message}", kind.name());
            }
            CameraEvent::Started | CameraEvent::Dropped { .. } | CameraEvent::Stopped => {}
            // An event a later 1.x adds: the Thing shows nothing of it.
            _ => {}
        }
    }

    /// What starting needs: the panels' bindings checked, and the camera followed.
    fn begin(self: &Arc<Self>, server: &Server) {
        let (panel, manual) = (self.panel(), self.manual());
        let panels = [("panel", &panel), (MANUAL, &manual)];
        self.affordances.started(server, &panels);
        let thing: Weak<CameraThing> = Arc::downgrade(self);
        let following = self
            .forwarder
            .start("camera thing", self.camera.subscribe(), move |e| {
                thing.upgrade().map(|thing| thing.told(e)).is_some()
            });
        if let Err(e) = following {
            tracing::error!("the camera's events won't be followed: {e}");
        }
    }
}

/// The panel's element for the vendor feature `f`: an input for its kind, or its value if
/// it can only be read.
fn feature(f: &Feature) -> Element {
    fn helped<I: Input + Into<Element>>(input: I, help: Option<&str>) -> Element {
        match help {
            Some(help) => input.help(help).into(),
            None => input.into(),
        }
    }
    let (name, label, help) = (f.name.as_str(), f.label.as_str(), f.help.as_deref());
    let shown = || {
        let mut shown = ReadOnly::new(name, label);
        if let FeatureKind::Number {
            unit: Some(unit), ..
        } = &f.kind
        {
            shown = shown.unit(unit);
        }
        match help {
            Some(help) => shown.help(help).into(),
            None => shown.into(),
        }
    };
    if !f.writable {
        return shown();
    }
    match &f.kind {
        FeatureKind::Bool => helped(Toggle::new(name, label), help),
        FeatureKind::Integer { min, max, step } => helped(
            Integer::new(name, label).range(*min, *max).step(*step),
            help,
        ),
        FeatureKind::Number { span, unit } => {
            let number = Number::new(name, label).range(span.min, span.max);
            let number = match unit {
                Some(unit) => number.unit(unit),
                None => number,
            };
            helped(number, help)
        }
        FeatureKind::Choice { choices } if !choices.is_empty() => {
            let choices = choices.iter().map(|c| (c.as_str(), c.as_str()));
            helped(Select::new(name, label, choices), help)
        }
        // A choice of nothing can't be made: it is shown.
        FeatureKind::Choice { .. } => shown(),
        FeatureKind::Text { max_len } => {
            let most = u32::try_from(*max_len).unwrap_or(u32::MAX);
            helped(TextField::new(name, label).max_length(most), help)
        }
    }
}

impl FromConfig for CameraThing {
    type Config = Claimed<Self>;

    fn from_config(config: Claimed<Self>) -> Self {
        config.thing()
    }
}

impl Extended for CameraThing {
    fn read_extra(&self, source: Source, name: &str) -> std::result::Result<Value, PropertyError> {
        match source {
            Source::Setting => extra::provider(self.provider.as_ref(), source, name)?.read(name),
            Source::Feature => (self.camera.feature(name)).map_err(|e| error::property(e, None)),
        }
    }

    fn write_extra(
        &self,
        source: Source,
        name: &str,
        value: Value,
    ) -> std::result::Result<(), PropertyError> {
        match source {
            Source::Setting => {
                extra::provider(self.provider.as_ref(), source, name)?.write(name, value)
            }
            Source::Feature => self.set_feature(name, &value),
        }
    }
}

impl Thing for CameraThing {
    fn definition() -> ThingDefinition<Self> {
        let exposure = FunctionalProperty::<CameraThing, f64>::blocking_getter(|t| {
            Ok(t.exposure_ms())
        })
        .blocking_setter(|t, ms| t.set_exposure(ms))
        .unit(units::MS)
        .doc(
            "How long each frame is exposed.\n\nIn ms, one the mode takes in its format: a value \
             between its steps is rounded to the nearest. Setting it takes the instrument lock.",
        );
        let gain = FunctionalProperty::<CameraThing, Option<f64>>::blocking_getter(|t| {
            Ok(t.camera.config().gain)
        })
        .blocking_setter(|t, gain| t.set_gain(gain))
        .doc(
            "The camera's gain.\n\nAs a factor, 1 being none, within its capabilities' range; \
             null for a camera without one. Setting it takes the instrument lock.",
        );
        let mode = FunctionalProperty::<CameraThing, u32>::blocking_getter(|t| {
            Ok(t.camera.config().mode)
        })
        .blocking_setter(|t, id| t.set_mode(id))
        .doc(
            "The readout mode, by its number.\n\nOne of its capabilities' modes. The pixel format \
             is kept where the mode gives it, the whole mode is read out, and the exposure \
             nearest the one it had is taken. While the camera streams, a change of mode is \
             busy. Setting it takes the instrument lock.",
        );
        let config = device::read_only(|t: &CameraThing| t.camera.config()).doc(
            "The configuration the camera applied.\n\nWhole: its mode, pixel format, binning and \
             how it bins, the region read out (the whole mode when null), its exposure in ms \
             and whether it sets it itself, its gain, its white balance and whether it sets it \
             itself, the frame rate it is held to, and its trigger. The same as `configured` \
             last told: a client reads it as it starts, and follows `configured` after.",
        );
        let capabilities = device::read_only(|t: &CameraThing| t.camera.capabilities()).doc(
            "What the camera can do.\n\nIts model, its modes and their formats, exposures in ms \
             and frame rates, its binnings, its region of interest, gain, white balance, frame \
             rate and triggers. Setting a vendor feature can change it: a client that keeps it \
             reads it again after `feature_set`, and after `configured`.",
        );
        let settings_ui = device::settings_ui(|t: &CameraThing| &t.affordances, |t| t.panel());
        let manual = device::read_only(|t: &CameraThing| t.affordances.serve(&t.manual())).doc(
            "The camera's settings, for the Settings tab.\n\nA panel, as `settings_ui` is, of its \
             exposure, gain and mode, its vendor features, and its provider's settings, each \
             element bound to what isn't served marked broken.",
        );
        let configured = EventSpec::new(|t: &CameraThing| &t.configured).doc(
            "The camera applied a configuration.\n\nAs it applied it, as an automatic setting \
             run once settled on it, or as it was fitted to what the camera can do once a vendor \
             feature changed that.",
        );
        let feature_set = EventSpec::new(|t: &CameraThing| &t.feature_set).doc(
            "A vendor feature was set.\n\nIts name, and its value now. What the camera can do may \
             have changed with it, so `capabilities` and `manual_camera_settings` are to be \
             read again.",
        );
        let definition = ThingDefinition::new("Camera")
            .description(
                "The camera, whatever camera fills the role: its exposure, gain and mode, and \
                 its settings' panels.",
            )
            .property("exposure", exposure)
            .property("gain", gain)
            .property("mode", mode)
            .property("config", config)
            .property("capabilities", capabilities)
            .property(names::SETTINGS_UI, settings_ui)
            .property(MANUAL, manual)
            .event("configured", configured)
            .event("feature_set", feature_set);
        extra::extended(definition)
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let server = ctx.server().clone();
        async move {
            tokio::task::spawn_blocking(move || self.begin(&server)).await?;
            Ok(())
        }
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.forwarder.stop().await;
    }
}

/// What the panel says above the provider's settings: the provider by `name`, and by `kind`,
/// as the configuration names it, in words, as a help text is shown as typed.
fn provided(name: &str, kind: &str) -> String {
    format!("{name}, {kind} in the configuration: its settings are read when the server starts.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_provider_is_named_in_words_above_its_settings() {
        assert_eq!(
            provided("Simulated camera", "sim-camera"),
            "Simulated camera, sim-camera in the configuration: its settings are read when the \
             server starts."
        );
        assert!(!provided("Basler", "pylon").contains('`'));
    }
}
