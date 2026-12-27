//! Illumination: a light's channels, each on or off at a level, and a flash for a capture;
//! the trait every light implements; and [`ManualIllumination`], a light set by hand, which
//! records what the user says of it. The rules every device keeps are ADR-0008's.

use crate::event::Events;
use crate::problem::{Problem, refuse};
use crate::span::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tetera_core::units::duration_ms;
use tetera_core::{Cancel, Error, ErrorKind, Result};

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

    /// What is wrong with `level` for `channel`, if anything.
    fn level_problem(channel: &LightChannel, level: f64) -> Option<Problem> {
        let why = if !(0.0..=1.0).contains(&level) {
            format!("{level} isn't a level, from 0 to 1")
        } else if !channel.dimmable && level != 0.0 && level != 1.0 {
            format!(
                "{} isn't dimmable, so it is 0 or 1, not {level}",
                channel.name
            )
        } else {
            return None;
        };
        Some(Problem::new("level", why))
    }

    /// Everything wrong with `state` for the channel named `channel`, each by its name in
    /// [`LightState`]: `level` or `colour_temperature_k`; a channel it doesn't have is
    /// `channel`. None if it takes it.
    pub fn problems(&self, channel: &str, state: &LightState) -> Vec<Problem> {
        let Ok(c) = self.channel(channel) else {
            return vec![Problem::new(
                "channel",
                format!("the light has no channel named {channel:?}"),
            )];
        };
        let mut problems: Vec<Problem> = Self::level_problem(c, state.level).into_iter().collect();
        let why = match (state.colour_temperature_k, c.colour_temperature_k) {
            (Some(k), Some(span)) if !span.holds(k) => Some(format!(
                "{k} K is beyond {channel}'s colour temperatures, {} to {} K",
                span.min, span.max
            )),
            (Some(k), None) => Some(format!(
                "{channel}'s colour temperature isn't set, so not to {k} K"
            )),
            _ => None,
        };
        problems.extend(why.map(|why| Problem::new("colour_temperature_k", why)));
        problems
    }

    /// Whether the channel named `channel` takes `state`: [`ErrorKind::NotFound`] if it
    /// has no such channel, as for the camera's features; an [`ErrorKind::InvalidArgument`]
    /// error naming every problem ([`IlluminationCapabilities::problems`]) if it doesn't
    /// take it. Every light checks its settings with this.
    pub fn check(&self, channel: &str, state: &LightState) -> Result<()> {
        self.channel(channel)?;
        refuse(&self.problems(channel, state))
    }

    /// Whether the channel named `channel` gives a flash at `level` for `duration`:
    /// `NotFound` if it has no such channel, and otherwise an `InvalidArgument` error naming
    /// every problem, as `channel`, `level` or `duration`.
    pub fn check_flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        let c = self.channel(channel)?;
        let Some(span) = c.flash_ms else {
            return refuse(&[Problem::new("channel", format!("{channel} doesn't flash"))]);
        };
        let mut problems: Vec<Problem> = Self::level_problem(c, level).into_iter().collect();
        let ms = duration_ms(duration);
        if !span.holds(ms) {
            problems.push(Problem::new(
                "duration",
                format!(
                    "{ms} ms is beyond {channel}'s flashes, {} to {} ms",
                    span.min, span.max
                ),
            ));
        }
        refuse(&problems)
    }
}

/// What a light tells its subscribers.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_hal::IlluminationEvent;
///
/// fn said(event: &IlluminationEvent) -> &'static str {
///     match event {
///         IlluminationEvent::Changed { .. } => "a channel set",
///         IlluminationEvent::Flash { .. } => "a flash",
///         IlluminationEvent::Error { .. } => "failed",
///         _ => "another event",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::IlluminationEvent;
/// # fn said(event: &IlluminationEvent) -> &'static str {
/// match event {
///     IlluminationEvent::Changed { .. } => "a channel set",
///     IlluminationEvent::Flash { .. } => "a flash",
///     IlluminationEvent::Error { .. } => "failed",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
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

/// A light, by channel, shared by every thread that uses it. Its methods block only as long
/// as the light takes to answer, except `wait`.
///
/// Errors: a channel it doesn't have is [`ErrorKind::NotFound`]; a setting or a flash the
/// capabilities refuse is [`ErrorKind::InvalidArgument`]; a setting or a flash during a
/// flash is [`ErrorKind::Busy`]; a fault, or a light that has gone, is
/// [`ErrorKind::Hardware`]. A refused call changes nothing, and sends no event.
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

    /// Waits until no flash is under way, and gives how each channel is set then, in the
    /// order of its capabilities' channels; at once if none is. Past `timeout`, by the
    /// light's clock, it is [`ErrorKind::Timeout`]; once `cancel` is cancelled,
    /// [`ErrorKind::Cancelled`]. Once it has returned, the events up to it have been sent.
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>>;

    /// A channel of its events from now on.
    fn subscribe(&self) -> Receiver<IlluminationEvent>;

    /// The light as its own type, for a crate that knows its kind: a simulator's controls,
    /// or a driver's own features. `None` unless the implementation offers it, as
    /// `Some(self)`, which [`FakeIllumination`](crate::fake::FakeIllumination) does, and
    /// [`ManualIllumination`] doesn't. Never for what this trait already says (ADR-0008,
    /// rule 9); [`Stage::as_any`](crate::Stage::as_any) shows its use.
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }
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

    fn wait(&self, _timeout: Duration, _cancel: &Cancel) -> Result<Vec<LightState>> {
        Ok(self
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{WAIT, illumination as contract};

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
                "level: 1.5 isn't a level, from 0 to 1",
            ),
            ("transmitted", lit(-0.1, None), "level: -0.1 isn't"),
            ("transmitted", lit(f64::NAN, None), "level: NaN isn't"),
            (
                "ring",
                lit(0.5, None),
                "level: ring isn't dimmable, so it is 0 or 1, not 0.5",
            ),
            (
                "transmitted",
                lit(0.5, Some(2_600.0)),
                "colour_temperature_k: 2600 K is beyond transmitted's colour temperatures, 2700 to 6500 K",
            ),
            (
                "transmitted",
                lit(0.5, Some(6_600.0)),
                "colour_temperature_k: 6600 K is beyond",
            ),
            (
                "ring",
                lit(1.0, Some(3_000.0)),
                "colour_temperature_k: ring's colour temperature isn't set, so not to 3000 K",
            ),
            (
                "transmitted",
                lit(2.0, Some(1.0)),
                "level: 2 isn't a level, from 0 to 1; colour_temperature_k: 1 K is beyond",
            ),
        ] {
            let e = caps.check(channel, &state).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().starts_with(says), "{e}");
        }
        let settings: Vec<String> = caps
            .problems("ring", &lit(0.5, Some(3_000.0)))
            .into_iter()
            .map(|p| p.setting)
            .collect();
        assert_eq!(settings, ["level", "colour_temperature_k"]);
        assert!(caps.problems("ring", &lit(1.0, None)).is_empty());
        let e = caps.check("uv", &lit(1.0, None)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert_eq!(
            caps.problems("uv", &lit(1.0, None)),
            [Problem::new(
                "channel",
                "the light has no channel named \"uv\""
            )]
        );
        caps.check_flash("transmitted", 0.5, Duration::from_millis(500))
            .unwrap();
        for (channel, level, ms, says) in [
            ("ring", 1.0, 10, "channel: ring doesn't flash"),
            ("transmitted", 2.0, 10, "level: 2 isn't a level"),
            (
                "transmitted",
                1.0,
                0,
                "duration: 0 ms is beyond transmitted's flashes, 1 to 500 ms",
            ),
            ("transmitted", 1.0, 501, "duration: 501 ms"),
            (
                "transmitted",
                -1.0,
                501,
                "level: -1 isn't a level, from 0 to 1; duration: 501 ms",
            ),
        ] {
            let e = caps
                .check_flash(channel, level, Duration::from_millis(ms))
                .unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().starts_with(says), "{e}");
        }
        assert_eq!(
            caps.check_flash("uv", 1.0, Duration::from_millis(1))
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );
    }

    #[test]
    fn the_manual_light_records_what_the_user_says_and_keeps_the_contract() {
        contract::all(&|| Box::new(ManualIllumination::new(caps())), WAIT);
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
        assert_eq!(
            light.wait(Duration::ZERO, &Cancel::new()).unwrap()[1],
            lit(1.0, None),
            "nothing to wait for, so how each is set"
        );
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
