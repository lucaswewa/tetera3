//! The fake light: two channels, set at once, and flashes timed on the clock; it fails when
//! asked. A flash ends when its time is up, seen whenever the light is read, and on time by
//! a thread of its own, as the fake stage's motions do.

use super::{Look, on_time, wait};
use crate::event::Events;
use crate::illumination::{
    Illumination, IlluminationCapabilities, IlluminationEvent, LightChannel, LightState,
};
use crate::span::Span;
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};

/// A fault the fake light shows when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IlluminationFault {
    /// The next setting or flash is refused, as a hardware error.
    RefuseSetting,
}

/// A flash under way.
struct Flash {
    channel: usize,
    /// How the channel was before it.
    restore: LightState,
    end: MonoTime,
}

struct State {
    states: Vec<LightState>,
    flash: Option<Flash>,
    finisher: Cancel,
    waits: Vec<Cancel>,
    refuse: bool,
}

struct Shared {
    capabilities: IlluminationCapabilities,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    events: Events<IlluminationEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings `s` to `now`: a flash whose time is up ends, the channel set back as it was.
    fn settle(&self, s: &mut State, now: MonoTime) {
        if s.flash.as_ref().is_none_or(|f| now < f.end) {
            return;
        }
        if let Some(f) = s.flash.take() {
            s.states[f.channel] = f.restore;
            self.events.emit(IlluminationEvent::Changed {
                channel: self.capabilities.channels[f.channel].name.clone(),
                state: f.restore,
            });
        }
        for wait in s.waits.drain(..) {
            wait.cancel();
        }
    }
}

/// A fake light: `transmitted`, dimmable from 2,700 to 6,500 K and flashing for 0.1 ms to
/// 1 s, and `reflected`, on or off, which doesn't flash. Both are off to begin with.
pub struct FakeIllumination {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for FakeIllumination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeIllumination").finish_non_exhaustive()
    }
}

impl FakeIllumination {
    /// A fake light, its time from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        let capabilities = IlluminationCapabilities {
            model: "Tetera fake light".into(),
            channels: vec![
                LightChannel {
                    name: "transmitted".into(),
                    dimmable: true,
                    colour_temperature_k: Some(Span {
                        min: 2_700.0,
                        max: 6_500.0,
                    }),
                    flash_ms: Some(Span {
                        min: 0.1,
                        max: 1_000.0,
                    }),
                },
                LightChannel {
                    name: "reflected".into(),
                    dimmable: false,
                    colour_temperature_k: None,
                    flash_ms: None,
                },
            ],
        };
        let states = vec![LightState::OFF; capabilities.channels.len()];
        Self {
            shared: Arc::new(Shared {
                capabilities,
                clock,
                state: Mutex::new(State {
                    states,
                    flash: None,
                    finisher: Cancel::new(),
                    waits: Vec::new(),
                    refuse: false,
                }),
                events: Events::default(),
            }),
        }
    }

    /// Shows `fault`.
    pub fn inject(&self, fault: IlluminationFault) {
        match fault {
            IlluminationFault::RefuseSetting => self.shared.lock().refuse = true,
        }
    }

    /// Its state, brought to now, and now.
    fn now(&self) -> (MutexGuard<'_, State>, MonoTime) {
        let mut s = self.shared.lock();
        let now = self.shared.clock.now();
        self.shared.settle(&mut s, now);
        (s, now)
    }
}

/// Ready for a setting or a flash: not refusing, and no flash under way.
fn ready(s: &mut State, caps: &IlluminationCapabilities) -> Result<()> {
    if std::mem::take(&mut s.refuse) {
        return Err(Error::hardware("the light refused the setting"));
    }
    if let Some(f) = &s.flash {
        return Err(Error::busy(format!(
            "the light's {} channel is flashing",
            caps.channels[f.channel].name
        )));
    }
    Ok(())
}

impl Illumination for FakeIllumination {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.shared.capabilities.clone()
    }

    fn state(&self, channel: &str) -> Result<LightState> {
        let i = self.shared.capabilities.index(channel)?;
        Ok(self.now().0.states[i])
    }

    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        let caps = &self.shared.capabilities;
        caps.check(channel, &state)?;
        let i = caps.index(channel)?;
        let mut s = self.now().0;
        ready(&mut s, caps)?;
        s.states[i] = state;
        self.shared.events.emit(IlluminationEvent::Changed {
            channel: channel.into(),
            state,
        });
        Ok(())
    }

    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        let caps = &self.shared.capabilities;
        caps.check_flash(channel, level, duration)?;
        let i = caps.index(channel)?;
        let (mut s, now) = self.now();
        ready(&mut s, caps)?;
        let restore = s.states[i];
        s.states[i] = LightState {
            on: true,
            level,
            ..restore
        };
        let end = now.saturating_add(duration);
        s.flash = Some(Flash {
            channel: i,
            restore,
            end,
        });
        self.shared.events.emit(IlluminationEvent::Flash {
            channel: channel.into(),
            level,
            duration,
        });
        let finisher = Cancel::new();
        s.finisher = finisher.clone();
        drop(s);
        let shared = self.shared.clone();
        on_time(
            &self.shared.clock,
            end,
            finisher,
            "fake light",
            move |now| {
                shared.settle(&mut shared.lock(), now);
            },
        )
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
        wait(&self.shared.clock, "light", timeout, cancel, || {
            let (mut s, _) = self.now();
            let Some(end) = s.flash.as_ref().map(|f| f.end) else {
                return Look::Done(Ok(s.states.clone()));
            };
            let wake = Cancel::new();
            s.waits.push(wake.clone());
            Look::NotYet {
                doing: "flashing".into(),
                end,
                wake,
            }
        })
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that a test reaches [`FakeIllumination::inject`] through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for FakeIllumination {
    fn drop(&mut self) {
        let mut s = self.shared.lock();
        s.finisher.cancel();
        for wait in s.waits.drain(..) {
            wait.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{WAIT, illumination as contract};
    use tetera_core::{ErrorKind, ManualClock, SystemClock};

    const SAFETY: Duration = Duration::from_secs(30);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_fake_light_keeps_the_contract() {
        contract::all(
            &|| Box::new(FakeIllumination::new(Arc::new(SystemClock::new()))),
            WAIT,
        );
    }

    #[test]
    fn a_flash_lights_its_channel_for_its_time_then_sets_it_back() {
        let clock = ManualClock::default();
        let light = FakeIllumination::new(Arc::new(clock.clone()));
        let events = light.subscribe();
        light.set_level("transmitted", 0.2).unwrap();
        light.flash("transmitted", 0.9, ms(20)).unwrap();
        let during = light.state("transmitted").unwrap();
        assert_eq!((during.on, during.level), (true, 0.9));
        for busy in [
            light.flash("transmitted", 0.9, ms(20)),
            light.set("reflected", LightState::OFF),
        ] {
            assert_eq!(busy.unwrap_err().kind(), ErrorKind::Busy);
        }
        let cancel = Cancel::new();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| light.wait(ms(5), &Cancel::new()));
            assert!(clock.wait_for_waiters(2, SAFETY));
            clock.advance(ms(5));
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Timeout, "no longer than asked");
            assert!(e.message().contains("still flashing after 5ms"), "{e}");
            let waiting = scope.spawn(|| light.wait(SAFETY, &cancel));
            assert!(clock.wait_for_waiters(2, SAFETY));
            cancel.cancel();
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Cancelled, "a cancel ends a wait");
            let waiting = scope.spawn(|| light.wait(ms(100), &Cancel::new()));
            assert!(clock.wait_for_waiters(2, SAFETY));
            clock.advance(ms(15));
            let states = waiting.join().unwrap().unwrap();
            assert_eq!(
                states,
                [
                    LightState {
                        on: false,
                        level: 0.2,
                        colour_temperature_k: None
                    },
                    LightState::OFF
                ]
            );
        });
        let after = light.state("transmitted").unwrap();
        assert_eq!((after.on, after.level), (false, 0.2), "back as it was");
        let seen: Vec<IlluminationEvent> = events.try_iter().collect();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(
            matches!(&seen[1], IlluminationEvent::Flash { duration, .. } if *duration == ms(20))
        );
        assert!(matches!(&seen[2], IlluminationEvent::Changed { state, .. } if *state == after));
    }

    #[test]
    fn a_refused_setting_comes_when_asked_and_changes_nothing() {
        let light = FakeIllumination::new(Arc::new(ManualClock::default()));
        light.inject(IlluminationFault::RefuseSetting);
        let e = light.on("reflected").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        assert_eq!(light.state("reflected").unwrap(), LightState::OFF);
        light.inject(IlluminationFault::RefuseSetting);
        let e = light.flash("transmitted", 1.0, ms(1)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        light.set_level("reflected", 1.0).unwrap();
        light.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert!(format!("{light:?}").contains("FakeIllumination"));
    }
}
