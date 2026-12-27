//! The `illumination` Thing (ADR-0021), over the host's [`Illumination`], whatever light it
//! is: microscope's `illumination` Thing, ported onto the HAL's channels.
//!
//! - **Its LED** is the light's first channel, as microscope's one LED was: `led_on` is
//!   whether it is on, `set_led` turns it on or off, at a level if one is given, and `flash`
//!   blinks it, to find which microscope it is. `light` is how every channel is set.
//! - **Both actions take the instrument lock**, since what they change is what a capture
//!   sees. A capture's own flash is the HAL's, which the acquisition starts (P1.15).

use crate::device::{self, Affordances, Provider, locked};
use crate::extra::{self, Claimed, Extended, Made, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, DataProperty, FromConfig, Prop, PropertyError, Server, Thing,
    ThingCtx, ThingDefinition,
};
use tetera_api_core::forward::Forwarder;
use tetera_api_core::{Host, error, lock, names};
use tetera_core::{Cancel, Clock, Error, ErrorKind, Result};
use tetera_ext_api::job::{InstrumentLock, LockUse};
use tetera_ext_api::ui::Panel;
use tetera_ext_api::workflow::Role;
use tetera_hal::{Illumination, IlluminationCapabilities, IlluminationEvent, LightState};

/// Its properties, as its definition gives them.
const PROPERTIES: &[&str] = &["led_on", "light", "capabilities", names::SETTINGS_UI];

/// Its actions, as its definition gives them.
const ACTIONS: &[&str] = &["set_led", "flash"];

/// How one of the light's channels is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub(crate) struct ChannelLight {
    /// The channel's name, such as `transmitted`.
    pub(crate) channel: String,
    /// Whether it is on.
    pub(crate) on: bool,
    /// Its level, from 0 to 1 of its fullest; kept while it is off.
    pub(crate) level: f64,
    /// Its colour temperature, in kelvin, if it is set.
    pub(crate) colour_temperature_k: Option<f64>,
}

/// What `set_led` sets.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SetLed {
    /// Whether the LED is to be on.
    pub(crate) led_on: bool,
    /// Its level, from 0 to 1 of its fullest: as it was, if not given. A channel that
    /// doesn't dim takes 0 or 1.
    pub(crate) level: Option<f64>,
}

impl Default for SetLed {
    fn default() -> Self {
        Self {
            led_on: true,
            level: None,
        }
    }
}

/// How `flash` blinks the LED.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Flash {
    /// How many times it goes off and on again, from 1 to 100.
    #[schemars(range(min = 1, max = 100))]
    pub(crate) number_of_flashes: u32,
    /// How long it stays off, and then on, each time, in ms: from 1 ms to 10 s.
    #[schemars(range(min = 1.0, max = 10_000.0), extend("unit" = "ms"))]
    pub(crate) dt: f64,
}

impl Default for Flash {
    fn default() -> Self {
        Self {
            number_of_flashes: 10,
            dt: 500.0,
        }
    }
}

/// The light, served as a Thing.
pub(crate) struct IlluminationThing {
    light: Arc<dyn Illumination>,
    /// What it can do, as it said when the Thing was made.
    caps: IlluminationCapabilities,
    clock: Arc<dyn Clock>,
    lock: Arc<dyn InstrumentLock>,
    provider: Option<Provider>,
    affordances: Affordances,
    led_on: Prop<bool>,
    lit: Prop<Vec<ChannelLight>>,
    /// Held while what the light said is put.
    seeing: Mutex<()>,
    forwarder: Forwarder,
}

impl IlluminationThing {
    /// The Thing of `host`'s light, `light`, with its provider's settings, as the properties
    /// its definition is to have: [`ErrorKind::InvalidArgument`] if it has no channel.
    pub(crate) fn new(host: &Host, light: Arc<dyn Illumination>) -> Result<Made<Self>> {
        let caps = light.capabilities();
        if caps.channels.is_empty() {
            return Err(Error::invalid_argument("the light has no channel"));
        }
        let lit = (caps.channels.iter())
            .map(|c| ChannelLight {
                channel: c.name.clone(),
                on: false,
                level: 0.0,
                colour_temperature_k: None,
            })
            .collect();
        let provider = Provider::of(host, Role::Illumination);
        let mut taken = extra::taken(&[PROPERTIES, ACTIONS]);
        let extras = extra::settings(names::ILLUMINATION, provider.as_ref(), &mut taken);
        let thing = Self {
            caps,
            light,
            clock: host.clock().clone(),
            lock: host.jobs().lock(),
            provider,
            affordances: Affordances::new(names::ILLUMINATION, PROPERTIES, ACTIONS).with(&extras),
            led_on: Prop::new(false),
            lit: Prop::new(lit),
            seeing: Mutex::new(()),
            forwarder: Forwarder::new(),
        };
        Ok(Made::new(thing, extras))
    }

    /// The provider's panel: an empty one, for a light no provider made.
    fn panel(&self) -> Panel {
        (self.provider.as_ref()).map_or_else(Panel::default, |p| p.panel.clone())
    }

    /// The LED's channel: the first.
    fn led(&self) -> &str {
        // It has one: `new` refuses a light without.
        self.caps.channels.first().map_or("", |c| c.name.as_str())
    }

    /// Puts what the light says of `channel`, `state`.
    fn saw(&self, channel: &str, state: &LightState) {
        let _seeing = locked(&self.seeing);
        let mut lit = self.lit.get();
        if let Some(one) = lit.iter_mut().find(|l| l.channel == channel) {
            let now = ChannelLight {
                channel: channel.to_owned(),
                on: state.on,
                level: state.level,
                colour_temperature_k: state.colour_temperature_k,
            };
            if *one != now {
                *one = now;
                // Its properties have no constraints, so nothing is refused.
                let _ = self.lit.set(lit);
            }
        }
        if channel == self.led() && self.led_on.get() != state.on {
            let _ = self.led_on.set(state.on);
        }
    }

    /// Reads how each channel is set, and puts it.
    fn refresh(&self) {
        for channel in &self.caps.channels {
            match self.light.state(&channel.name) {
                Ok(state) => self.saw(&channel.name, &state),
                Err(e) => tracing::debug!("the light's {} can't be read: {e}", channel.name),
            }
        }
    }

    /// What the light told. A change, or a flash, is read afresh, so that one told late
    /// never puts back what an action has put since.
    fn told(&self, event: IlluminationEvent) {
        match event {
            IlluminationEvent::Changed { .. } | IlluminationEvent::Flash { .. } => self.refresh(),
            IlluminationEvent::Error { kind, message } => {
                tracing::warn!("the light failed: {}: {message}", kind.name());
            }
            // An event a later 1.x adds: what the light is now is read afresh.
            _ => self.refresh(),
        }
    }

    /// What starting needs: the panel's bindings checked, what the light is now read, and
    /// the light followed.
    fn begin(self: &Arc<Self>, server: &Server) {
        let panel = self.panel();
        self.affordances.started(server, &[("panel", &panel)]);
        // Told from before it is read, so that nothing between is missed.
        let events = self.light.subscribe();
        self.refresh();
        let thing: Weak<IlluminationThing> = Arc::downgrade(self);
        let following = self
            .forwarder
            .start("illumination thing", events, move |e| {
                thing.upgrade().map(|thing| thing.told(e)).is_some()
            });
        if let Err(e) = following {
            tracing::error!("the light's events won't be followed: {e}");
        }
    }

    /// Takes the instrument lock for `kind`, titled `title`, and does `work` with the light,
    /// off the async threads.
    async fn with_light<R, F>(
        self: Arc<Self>,
        ctx: ActionCtx,
        kind: &str,
        title: &str,
        work: F,
    ) -> std::result::Result<R, ActionError>
    where
        F: FnOnce(&IlluminationThing, &Cancel) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let claim = lock::claim(&ctx, kind, title, &device::owner(&ctx));
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let thing = self.clone();
        let done = device::blocking(&ctx, move |cancel| work(&thing, cancel));
        done.await.map_err(error::action)
    }

    async fn set_led(
        self: Arc<Self>,
        ctx: ActionCtx,
        set: SetLed,
    ) -> std::result::Result<bool, ActionError> {
        let title = if set.led_on {
            "Turning the LED on"
        } else {
            "Turning the LED off"
        };
        self.with_light(ctx, "illumination.set_led", title, move |t, _| {
            let led = t.led();
            let mut state = t.light.state(led)?;
            state.on = set.led_on;
            if let Some(level) = set.level {
                state.level = level;
            }
            t.light.set(led, state)?;
            let now = t.light.state(led)?;
            t.saw(led, &now);
            Ok(now.on)
        })
        .await
    }

    async fn flash(
        self: Arc<Self>,
        ctx: ActionCtx,
        flash: Flash,
    ) -> std::result::Result<bool, ActionError> {
        let Flash {
            number_of_flashes,
            dt,
        } = flash;
        // Its schema keeps both within their bounds.
        let wait = Duration::try_from_secs_f64(dt / 1e3)
            .map_err(|_| error::action(Error::invalid_argument(format!("{dt} ms isn't a time"))))?;
        self.with_light(
            ctx,
            "illumination.flash",
            "Flashing the LED",
            move |t, cancel| {
                let led = t.led();
                let blinked = (0..number_of_flashes).try_for_each(|_| -> Result<()> {
                    t.light.off(led)?;
                    t.clock.wait_for(wait, cancel)?;
                    t.light.on(led)?;
                    t.clock.wait_for(wait, cancel)?;
                    Ok(())
                });
                // It ends on, as microscope's did, even when it is cancelled.
                if let Err(e) = &blinked
                    && e.kind() == ErrorKind::Cancelled
                {
                    t.light.on(led)?;
                }
                blinked?;
                Ok(t.light.state(led)?.on)
            },
        )
        .await
    }
}

impl FromConfig for IlluminationThing {
    type Config = Claimed<Self>;

    fn from_config(config: Claimed<Self>) -> Self {
        config.thing()
    }
}

impl Extended for IlluminationThing {
    fn read_extra(&self, source: Source, name: &str) -> std::result::Result<Value, PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.read(name)
    }

    fn write_extra(
        &self,
        source: Source,
        name: &str,
        value: Value,
    ) -> std::result::Result<(), PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.write(name, value)
    }
}

impl Thing for IlluminationThing {
    fn definition() -> ThingDefinition<Self> {
        let led_on = DataProperty::new(|t: &IlluminationThing| &t.led_on)
            .read_only()
            .doc("Whether the LED is on.\n\nThe light's first channel, as `set_led` sets it.");
        let light = DataProperty::new(|t: &IlluminationThing| &t.lit)
            .read_only()
            .doc(
                "How each of the light's channels is set.\n\nIn the order of its capabilities: \
                 on or off, its level from 0 to 1, and its colour temperature in kelvin if it \
                 is set.",
            );
        let capabilities = device::read_only(|t: &IlluminationThing| t.caps.clone()).doc(
            "What the light can do.\n\nIts model, and its channels: whether each dims, the \
             colour temperatures it gives, and how long its flashes can be, in ms.",
        );
        let settings_ui =
            device::settings_ui(|t: &IlluminationThing| &t.affordances, |t| t.panel());
        let set_led = Action::new(|t: Arc<IlluminationThing>, ctx, set: SetLed| {
            t.set_led(ctx, set)
        })
        .doc(
            "Turns the LED on, or off.\n\nAt `level`, from 0 to 1, if it is given: as it was if \
             not. It takes the instrument lock, and gives whether the LED is on.",
        );
        let flash = Action::new(|t: Arc<IlluminationThing>, ctx, flash: Flash| {
            t.flash(ctx, flash)
        })
        .doc(
            "Blinks the LED, to tell which microscope this is.\n\n`number_of_flashes` times, it \
             goes off for `dt` ms and on for `dt` ms, and it ends on, even when it is \
             cancelled. It takes the instrument lock, and gives whether the LED is on.",
        );
        let definition = ThingDefinition::new("Illumination")
            .description(
                "The light, whatever light fills the role: its LED, the first channel, and how \
                 each channel is set.",
            )
            .property("led_on", led_on)
            .property("light", light)
            .property("capabilities", capabilities)
            .property(names::SETTINGS_UI, settings_ui)
            .action("set_led", set_led)
            .action("flash", flash);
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
