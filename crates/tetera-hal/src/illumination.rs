//! Illumination: a light's channels, each on or off at a level, and a flash for a capture;
//! the trait every light implements; and [`ManualIllumination`], a light set by hand, which
//! records what the user says of it.

use crate::event::Events;
use crate::span::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tetera_core::units::duration_ms;
use tetera_core::{Error, ErrorKind, Result};

/// One of a light's channels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightChannel {
    /// Its name, such as `transmitted`.
    pub name: String,
    /// Whether its level is set between 0 and 1; if not, it is 0 or 1.
    pub dimmable: bool,
    /// The colour temperatures it gives, in kelvin, if they can be set.
    pub colour_temperature_k: Option<Span>,
    /// How long its flashes can be, in ms, if it flashes.
    pub flash_ms: Option<Span>,
}

/// What a light can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IlluminationCapabilities {
    /// Its maker and model.
    pub model: String,
    /// Its channels.
    pub channels: Vec<LightChannel>,
}

/// How a channel is set.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightState {
    /// Whether it is on.
    pub on: bool,
    /// Its level, from 0 to 1 of its fullest; kept while it is off.
    pub level: f64,
    /// Its colour temperature, in kelvin, if it is set.
    pub colour_temperature_k: Option<f64>,
}

impl LightState {
    /// Off, at a level of 0.
    pub const OFF: Self = Self {
        on: false,
        level: 0.0,
        colour_temperature_k: None,
    };
}

impl IlluminationCapabilities {
    /// The channel named `name`.
    pub fn channel(&self, name: &str) -> Result<&LightChannel> {
        self.index(name).map(|i| &self.channels[i])
    }

    /// Where the channel named `name` is in [`IlluminationCapabilities::channels`].
    pub fn index(&self, name: &str) -> Result<usize> {
        self.channels
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| Error::not_found(format!("the light has no channel named {name:?}")))
    }

    /// Whether `level` is one the channel takes.
    fn check_level(channel: &LightChannel, level: f64) -> Result<()> {
        let bad = |what: String| Err(Error::invalid_argument(format!("{}: {what}", channel.name)));
        if !(0.0..=1.0).contains(&level) {
            return bad(format!("a level of {level}; it is from 0 to 1"));
        }
        if !channel.dimmable && level != 0.0 && level != 1.0 {
            return bad(format!(
                "a level of {level}; it isn't dimmable, so it is 0 or 1"
            ));
        }
        Ok(())
    }

    /// Whether `state` is one the channel named `channel` takes, saying what is wrong.
    pub fn check(&self, channel: &str, state: &LightState) -> Result<()> {
        let c = self.channel(channel)?;
        Self::check_level(c, state.level)?;
        match (state.colour_temperature_k, c.colour_temperature_k) {
            (Some(k), Some(span)) if !span.holds(k) => Err(Error::invalid_argument(format!(
                "{channel}: {k} K; its colour temperature is from {} to {} K",
                span.min, span.max
            ))),
            (Some(k), None) => Err(Error::invalid_argument(format!(
                "{channel}: {k} K; its colour temperature isn't set"
            ))),
            _ => Ok(()),
        }
    }

    /// Whether the channel named `channel` gives a flash at `level` for `duration`.
    pub fn check_flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        let c = self.channel(channel)?;
        let Some(span) = c.flash_ms else {
            return Err(Error::invalid_argument(format!("{channel} doesn't flash")));
        };
        Self::check_level(c, level)?;
        let ms = duration_ms(duration);
        if !span.holds(ms) {
            return Err(Error::invalid_argument(format!(
                "{channel}: a flash of {ms} ms; its flashes are from {} to {} ms",
                span.min, span.max
            )));
        }
        Ok(())
    }
}

/// What a light tells its subscribers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum IlluminationEvent {
    /// A channel was set, or a flash ended and set it back.
    Changed {
        /// The channel.
        channel: String,
        /// How it is set now.
        state: LightState,
    },
    /// A flash began.
    Flash {
        /// The channel.
        channel: String,
        /// Its level.
        level: f64,
        /// How long it lasts, in ms.
        #[serde(with = "tetera_core::units::ms")]
        #[schemars(with = "f64")]
        duration: Duration,
    },
    /// It failed.
    Error {
        /// The kind of failure.
        kind: ErrorKind,
        /// What went wrong.
        message: String,
    },
}

/// A light, by channel. Its methods block only as long as the light takes to answer, except
/// `wait`, and it is shared by every thread that uses it.
pub trait Illumination: Send + Sync {
    /// What it can do.
    fn capabilities(&self) -> IlluminationCapabilities;

    /// How the channel named `channel` is set: during a flash, as the flash lights it.
    fn state(&self, channel: &str) -> Result<LightState>;

    /// Sets the channel named `channel` to `state`. A state it can't take is refused, as is a
    /// setting during a flash (`Busy`).
    fn set(&self, channel: &str, state: LightState) -> Result<()>;

    /// Turns the channel on, at the level it has.
    fn on(&self, channel: &str) -> Result<()> {
        let state = self.state(channel)?;
        self.set(channel, LightState { on: true, ..state })
    }

    /// Turns the channel off, keeping its level.
    fn off(&self, channel: &str) -> Result<()> {
        let state = self.state(channel)?;
        self.set(channel, LightState { on: false, ..state })
    }

    /// Sets the channel's level, on or off as it is.
    fn set_level(&self, channel: &str, level: f64) -> Result<()> {
        let state = self.state(channel)?;
        self.set(channel, LightState { level, ..state })
    }

    /// Starts a flash for a capture: the channel on at `level` for `duration`, then back as
    /// it was. One it can't give is refused, as is a flash during another (`Busy`).
    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()>;

    /// Waits until no flash is under way: an error if `timeout` passes first, by the light's
    /// clock.
    fn wait(&self, timeout: Duration) -> Result<()>;

    /// A channel of its events from now on.
    fn subscribe(&self) -> Receiver<IlluminationEvent>;
}

/// A light set by hand, which records what the user says of it; it doesn't flash. Every
/// channel is off to begin with.
#[derive(Debug)]
pub struct ManualIllumination {
    capabilities: IlluminationCapabilities,
    states: Mutex<Vec<LightState>>,
    events: Events<IlluminationEvent>,
}

impl ManualIllumination {
    /// A light with `capabilities`, its flashes taken away: it can't give them.
    pub fn new(mut capabilities: IlluminationCapabilities) -> Self {
        for channel in &mut capabilities.channels {
            channel.flash_ms = None;
        }
        Self {
            states: Mutex::new(vec![LightState::OFF; capabilities.channels.len()]),
            capabilities,
            events: Events::default(),
        }
    }
}

impl Illumination for ManualIllumination {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.capabilities.clone()
    }

    fn state(&self, channel: &str) -> Result<LightState> {
        let i = self.capabilities.index(channel)?;
        Ok(self.states.lock().unwrap_or_else(PoisonError::into_inner)[i])
    }

    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        self.capabilities.check(channel, &state)?;
        let i = self.capabilities.index(channel)?;
        self.states.lock().unwrap_or_else(PoisonError::into_inner)[i] = state;
        self.events.emit(IlluminationEvent::Changed {
            channel: channel.into(),
            state,
        });
        Ok(())
    }

    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        self.capabilities.check_flash(channel, level, duration)
    }

    fn wait(&self, _timeout: Duration) -> Result<()> {
        Ok(())
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::illumination as contract;

    fn caps() -> IlluminationCapabilities {
        IlluminationCapabilities {
            model: "a lamp".into(),
            channels: vec![
                LightChannel {
                    name: "transmitted".into(),
                    dimmable: true,
                    colour_temperature_k: Some(Span {
                        min: 2_700.0,
                        max: 6_500.0,
                    }),
                    flash_ms: Some(Span {
                        min: 1.0,
                        max: 500.0,
                    }),
                },
                LightChannel {
                    name: "ring".into(),
                    dimmable: false,
                    colour_temperature_k: None,
                    flash_ms: None,
                },
            ],
        }
    }

    fn lit(level: f64, k: Option<f64>) -> LightState {
        LightState {
            on: true,
            level,
            colour_temperature_k: k,
        }
    }

    #[test]
    fn each_thing_wrong_with_a_light_state_or_a_flash_is_said() {
        let caps = caps();
        for (channel, state) in [
            ("transmitted", lit(0.0, None)),
            ("transmitted", lit(0.5, Some(2_700.0))),
            ("transmitted", lit(1.0, Some(6_500.0))),
            ("ring", lit(0.0, None)),
            ("ring", lit(1.0, None)),
        ] {
            caps.check(channel, &state)
                .unwrap_or_else(|e| panic!("{channel} {state:?}: {e}"));
        }
        for (channel, state, says) in [
            (
                "transmitted",
                lit(1.5, None),
                "transmitted: a level of 1.5; it is from 0 to 1",
            ),
            ("transmitted", lit(-0.1, None), "from 0 to 1"),
            ("transmitted", lit(f64::NAN, None), "from 0 to 1"),
            (
                "ring",
                lit(0.5, None),
                "ring: a level of 0.5; it isn't dimmable",
            ),
            (
                "transmitted",
                lit(0.5, Some(2_600.0)),
                "2600 K; its colour temperature is from 2700 to 6500 K",
            ),
            (
                "transmitted",
                lit(0.5, Some(6_600.0)),
                "from 2700 to 6500 K",
            ),
            (
                "ring",
                lit(1.0, Some(3_000.0)),
                "ring: 3000 K; its colour temperature isn't set",
            ),
        ] {
            let e = caps.check(channel, &state).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().contains(says), "{e}");
        }
        let e = caps.check("uv", &lit(1.0, None)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        caps.check_flash("transmitted", 0.5, Duration::from_millis(500))
            .unwrap();
        for (channel, level, ms, says) in [
            ("ring", 1.0, 10, "ring doesn't flash"),
            ("transmitted", 2.0, 10, "a level of 2"),
            (
                "transmitted",
                1.0,
                0,
                "a flash of 0 ms; its flashes are from 1 to 500 ms",
            ),
            ("transmitted", 1.0, 501, "a flash of 501 ms"),
        ] {
            let e = caps
                .check_flash(channel, level, Duration::from_millis(ms))
                .unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().contains(says), "{e}");
        }
    }

    #[test]
    fn the_manual_light_records_what_the_user_says_and_keeps_the_contract() {
        contract::all(&|| Box::new(ManualIllumination::new(caps())));
        let light = ManualIllumination::new(caps());
        let events = light.subscribe();
        assert_eq!(
            light.capabilities().channels[0].flash_ms,
            None,
            "it can't flash"
        );
        assert_eq!(
            light.state("ring").unwrap(),
            LightState::OFF,
            "off, to begin with"
        );
        light.set("ring", lit(1.0, None)).unwrap();
        light.set("transmitted", lit(0.8, Some(3_200.0))).unwrap();
        light.off("transmitted").unwrap();
        assert_eq!(light.state("ring").unwrap(), lit(1.0, None));
        let off = light.state("transmitted").unwrap();
        assert_eq!((off.on, off.level), (false, 0.8), "off, keeping its level");
        assert!(light.set("ring", lit(0.5, None)).is_err());
        assert_eq!(light.state("ring").unwrap(), lit(1.0, None), "unchanged");
        assert_eq!(light.state("uv").unwrap_err().kind(), ErrorKind::NotFound);
        let seen: Vec<IlluminationEvent> = events.try_iter().collect();
        assert_eq!(seen.len(), 3);
        assert_eq!(
            serde_json::to_string(&seen[1]).unwrap(),
            r#"{"event":"changed","channel":"transmitted","state":{"on":true,"level":0.8,"colour_temperature_k":3200.0}}"#
        );
        let flash = IlluminationEvent::Flash {
            channel: "transmitted".into(),
            level: 1.0,
            duration: Duration::from_micros(2_500),
        };
        let json = serde_json::to_string(&flash).unwrap();
        assert!(json.contains(r#""duration":2.5"#), "{json}");
        assert_eq!(
            serde_json::from_str::<IlluminationEvent>(&json).unwrap(),
            flash
        );
    }
}
