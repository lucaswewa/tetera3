//! The illumination's contract suite: what any light must do, as checks that panic with what
//! went wrong. Each light's tests run [`all`]: the fake and the manual light now, the
//! virtual light and any driver later. As the stage's suite, it runs on the light's own
//! time and never sleeps for a set time: it waits through [`Illumination::wait`], and
//! checks that nothing more comes once a call or a wait has returned. A check that waits
//! fails past the safety net it is given, `net`: [`WAIT`](super::WAIT) for a light that
//! keeps its rules.

use crate::illumination::{Illumination, IlluminationCapabilities, IlluminationEvent, LightState};
use crate::span::Span;
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind};

/// How long a flash lasts that the suite cancels a wait during, at most, in ms.
const LONG_FLASH_MS: f64 = 100.0;

/// Every check, each on a fresh light from `make`, each failing past `net`.
pub fn all(make: &dyn Fn() -> Box<dyn Illumination>, net: Duration) {
    capabilities_are_sound(&*make(), net);
    a_setting_is_kept_and_said(&*make());
    a_setting_it_cant_take_is_refused(&*make(), net);
    a_flash_lights_its_channel_then_sets_it_back(&*make(), net);
    a_cancel_ends_a_wait(&*make(), net);
}

/// How each channel is set once no flash is under way, waited for, `after` what.
fn still(light: &dyn Illumination, net: Duration, after: &str) -> Vec<LightState> {
    light
        .wait(net, &Cancel::new())
        .unwrap_or_else(|e| panic!("{after}, a wait: {e}"))
}

/// The kind of error `result` is, if it is one.
fn kind<T>(result: tetera_core::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// Whether `span` is a sound range of things above zero.
fn sound(span: Option<Span>) -> bool {
    span.is_none_or(|s| s.min.is_finite() && s.max.is_finite() && 0.0 < s.min && s.min <= s.max)
}

/// A state the channel named `name` takes: on, at a level it takes, its warmest colour if
/// it has one.
fn a_state(caps: &IlluminationCapabilities, name: &str) -> LightState {
    let c = caps.channel(name).expect("a channel");
    LightState {
        on: true,
        level: if c.dimmable { 0.5 } else { 1.0 },
        colour_temperature_k: c.colour_temperature_k.map(|s| s.min),
    }
}

/// It has a channel; each is named, once; its ranges are sound; how each is set now is one
/// it takes; its capabilities survive JSON.
pub fn capabilities_are_sound(light: &dyn Illumination, net: Duration) {
    let caps = light.capabilities();
    assert!(!caps.channels.is_empty(), "a light has a channel");
    for (i, c) in caps.channels.iter().enumerate() {
        assert!(!c.name.trim().is_empty(), "channel {} is named", i + 1);
        assert!(
            caps.channels[..i].iter().all(|p| p.name != c.name),
            "{} is named once",
            c.name
        );
        assert!(
            sound(c.colour_temperature_k),
            "{}'s colour temperatures",
            c.name
        );
        assert!(sound(c.flash_ms), "{}'s flashes", c.name);
        let state = light.state(&c.name).expect("its state");
        caps.check(&c.name, &state)
            .expect("how a channel is set is a state it takes");
    }
    let states = still(light, net, "with nothing under way");
    let read: Vec<LightState> = caps
        .channels
        .iter()
        .map(|c| light.state(&c.name).expect("its state"))
        .collect();
    assert_eq!(
        states, read,
        "a wait gives how each channel is set, in order"
    );
    let json = serde_json::to_string(&caps).expect("capabilities are JSON");
    assert_eq!(
        serde_json::from_str::<IlluminationCapabilities>(&json).expect("and back"),
        caps
    );
}

/// What a channel is set to, it is, and says so; off keeps its level, and on and a level
/// set alone change only themselves.
pub fn a_setting_is_kept_and_said(light: &dyn Illumination) {
    let caps = light.capabilities();
    for c in &caps.channels {
        let events = light.subscribe();
        let state = a_state(&caps, &c.name);
        light.set(&c.name, state).expect("a setting");
        assert_eq!(
            light.state(&c.name).expect("its state"),
            state,
            "a setting is kept"
        );
        assert_eq!(
            events.try_iter().last(),
            Some(IlluminationEvent::Changed {
                channel: c.name.clone(),
                state
            }),
            "it says {} was set",
            c.name
        );
        light.off(&c.name).expect("off");
        let off = light.state(&c.name).expect("its state");
        assert_eq!(
            off,
            LightState { on: false, ..state },
            "off keeps its level"
        );
        let level = if c.dimmable { 0.25 } else { 0.0 };
        light.set_level(&c.name, level).expect("a level");
        light.on(&c.name).expect("on");
        let on = light.state(&c.name).expect("its state");
        assert_eq!(
            on,
            LightState {
                on: true,
                level,
                ..state
            },
            "on, at its level"
        );
    }
}

/// A level beyond 0 to 1, a level between them for a channel that doesn't dim, a colour
/// temperature it doesn't give, or a channel it doesn't have, is refused: nothing
/// changes, and nothing is said.
pub fn a_setting_it_cant_take_is_refused(light: &dyn Illumination, net: Duration) {
    let caps = light.capabilities();
    let events = light.subscribe();
    assert_eq!(
        kind(light.set("no such channel", LightState::OFF)),
        Some(ErrorKind::NotFound),
        "a channel it doesn't have"
    );
    for c in &caps.channels {
        let before = light.state(&c.name).expect("its state");
        let good = a_state(&caps, &c.name);
        let mut bad = vec![
            ("a level of 1.5", LightState { level: 1.5, ..good }),
            (
                "a level of NaN",
                LightState {
                    level: f64::NAN,
                    ..good
                },
            ),
        ];
        if !c.dimmable {
            bad.push((
                "a level of 0.5, undimmed",
                LightState { level: 0.5, ..good },
            ));
        }
        let k = match c.colour_temperature_k {
            Some(span) => span.max + 1.0,
            None => 3_000.0,
        };
        bad.push((
            "a colour it doesn't give",
            LightState {
                colour_temperature_k: Some(k),
                ..good
            },
        ));
        for (what, state) in bad {
            assert_eq!(
                kind(light.set(&c.name, state)),
                Some(ErrorKind::InvalidArgument),
                "{}: {what} is refused",
                c.name
            );
        }
        let after = light.state(&c.name).expect("its state");
        assert_eq!(after, before, "a refused setting changes nothing");
    }
    still(light, net, "after refusals");
    let seen: Vec<IlluminationEvent> = events.try_iter().collect();
    assert!(seen.is_empty(), "a refused setting says nothing: {seen:?}");
}

/// A flash lights its channel and says so, then sets it back as it was, once it ends; a
/// channel that doesn't flash, or a flash longer than it gives, is refused.
pub fn a_flash_lights_its_channel_then_sets_it_back(light: &dyn Illumination, net: Duration) {
    let caps = light.capabilities();
    for c in &caps.channels {
        let Some(span) = c.flash_ms else {
            assert_eq!(
                kind(light.flash(&c.name, 1.0, Duration::from_millis(1))),
                Some(ErrorKind::InvalidArgument),
                "{} doesn't flash, so refuses to",
                c.name
            );
            continue;
        };
        let too_long = Duration::from_secs_f64((span.max + 1.0) / 1_000.0);
        assert_eq!(
            kind(light.flash(&c.name, 1.0, too_long)),
            Some(ErrorKind::InvalidArgument),
            "{}: a flash longer than it gives",
            c.name
        );
        let before = light.state(&c.name).expect("its state");
        let events = light.subscribe();
        let ms = span.min.max(1.0).min(span.max);
        light
            .flash(&c.name, 1.0, Duration::from_secs_f64(ms / 1_000.0))
            .expect("a flash");
        let after = still(light, net, "after a flash");
        let i = caps.index(&c.name).expect("its index");
        assert_eq!(after[i], before, "a flash sets {} back as it was", c.name);
        assert_eq!(
            light.state(&c.name).expect("its state"),
            before,
            "once a flash has been waited for, it stays set back"
        );
        let seen: Vec<IlluminationEvent> = events.try_iter().collect();
        assert!(
            matches!(seen.first(), Some(IlluminationEvent::Flash { channel, level, .. }) if *channel == c.name && *level == 1.0),
            "it says it flashed: {seen:?}"
        );
        assert!(
            matches!(seen.last(), Some(IlluminationEvent::Changed { state, .. }) if *state == before),
            "it says it was set back: {seen:?}"
        );
    }
}

/// A wait whose cancel has come, during a flash, ends at once as cancelled; or, if the
/// flash has ended by then, gives the channel set back.
pub fn a_cancel_ends_a_wait(light: &dyn Illumination, net: Duration) {
    let caps = light.capabilities();
    let Some((i, c)) = caps
        .channels
        .iter()
        .enumerate()
        .find(|(_, c)| c.flash_ms.is_some())
    else {
        return;
    };
    let span = c.flash_ms.expect("it flashes");
    light.off(&c.name).expect("off");
    let before = light.state(&c.name).expect("its state");
    let ms = LONG_FLASH_MS.min(span.max).max(span.min);
    light
        .flash(&c.name, 1.0, Duration::from_secs_f64(ms / 1_000.0))
        .expect("a flash");
    let cancel = Cancel::new();
    cancel.cancel();
    let waited = light.wait(net, &cancel);
    still(light, net, "after a flash");
    match waited {
        Err(e) => assert_eq!(
            e.kind(),
            ErrorKind::Cancelled,
            "a cancelled wait ends at once, as cancelled: {e}"
        ),
        Ok(states) => assert_eq!(
            states[i], before,
            "a cancelled wait ends at once, as cancelled, while the light flashes"
        ),
    }
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a light flawed on purpose, in one way for each check, fails it.
    use super::*;
    use crate::contract::WAIT;
    use crate::fake::illumination::FakeIllumination;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use tetera_core::{Cancel, Result, SystemClock};

    /// What is wrong with a flawed light.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// It has no channels.
        NoChannels,
        /// It forgets what it is set to.
        Forgets,
        /// It takes a level beyond 0 to 1 as the nearest it gives.
        Clamps,
        /// A flash lights its channel and leaves it lit.
        NeverSetsBack,
        /// It says nothing.
        Silent,
        /// A cancelled wait gives how it is set, as if the flash had ended.
        CancelReadsAsDone,
        /// It says it set what it refuses, as it was.
        SaysRefusals,
    }

    struct Flawed {
        light: FakeIllumination,
        flaw: Flaw,
    }

    fn flawed(flaw: Flaw) -> Flawed {
        Flawed {
            light: FakeIllumination::new(Arc::new(SystemClock::new())),
            flaw,
        }
    }

    impl Illumination for Flawed {
        fn capabilities(&self) -> IlluminationCapabilities {
            let mut caps = self.light.capabilities();
            if self.flaw == Flaw::NoChannels {
                caps.channels.clear();
            }
            caps
        }

        fn state(&self, channel: &str) -> Result<LightState> {
            if self.flaw == Flaw::Forgets {
                self.light.state(channel)?;
                return Ok(LightState::OFF);
            }
            self.light.state(channel)
        }

        fn set(&self, channel: &str, state: LightState) -> Result<()> {
            if self.flaw == Flaw::SaysRefusals
                && let Err(e) = self.light.capabilities().check(channel, &state)
            {
                let was = self.light.state(channel)?;
                self.light.set(channel, was)?;
                return Err(e);
            }
            if self.flaw == Flaw::Clamps && state.level > 1.0 {
                return self.light.set(
                    channel,
                    LightState {
                        level: 1.0,
                        ..state
                    },
                );
            }
            self.light.set(channel, state)
        }

        fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
            if self.flaw == Flaw::NeverSetsBack {
                self.light
                    .capabilities()
                    .check_flash(channel, level, duration)?;
                let state = self.light.state(channel)?;
                return self.light.set(
                    channel,
                    LightState {
                        on: true,
                        level,
                        ..state
                    },
                );
            }
            self.light.flash(channel, level, duration)
        }

        fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
            if self.flaw == Flaw::CancelReadsAsDone && cancel.is_cancelled() {
                let caps = self.light.capabilities();
                return caps
                    .channels
                    .iter()
                    .map(|c| self.light.state(&c.name))
                    .collect();
            }
            self.light.wait(timeout, cancel)
        }

        fn subscribe(&self) -> Receiver<IlluminationEvent> {
            if self.flaw == Flaw::Silent {
                return channel().1;
            }
            self.light.subscribe()
        }
    }

    #[test]
    #[should_panic(expected = "a light has a channel")]
    fn a_light_without_channels_fails() {
        capabilities_are_sound(&flawed(Flaw::NoChannels), WAIT);
    }

    #[test]
    #[should_panic(expected = "a setting is kept")]
    fn a_light_that_forgets_its_setting_fails() {
        a_setting_is_kept_and_said(&flawed(Flaw::Forgets));
    }

    #[test]
    #[should_panic(expected = "it says transmitted was set")]
    fn a_silent_light_fails() {
        a_setting_is_kept_and_said(&flawed(Flaw::Silent));
    }

    #[test]
    #[should_panic(expected = "a level of 1.5 is refused")]
    fn a_light_that_clamps_its_level_fails() {
        a_setting_it_cant_take_is_refused(&flawed(Flaw::Clamps), WAIT);
    }

    #[test]
    #[should_panic(expected = "a flash sets transmitted back")]
    fn a_light_that_doesnt_set_a_flash_back_fails() {
        a_flash_lights_its_channel_then_sets_it_back(&flawed(Flaw::NeverSetsBack), WAIT);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait ends at once")]
    fn a_light_whose_cancelled_wait_reads_as_done_fails() {
        a_cancel_ends_a_wait(&flawed(Flaw::CancelReadsAsDone), WAIT);
    }

    #[test]
    #[should_panic(expected = "a refused setting says nothing")]
    fn a_light_that_says_a_refused_setting_fails() {
        a_setting_it_cant_take_is_refused(&flawed(Flaw::SaysRefusals), WAIT);
    }
}
