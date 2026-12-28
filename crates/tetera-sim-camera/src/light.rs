//! The light (ADR-0016): how bright it is, how warm, and how evenly it fills the field, with
//! the objective's vignetting; and what an instrument's light gives as its state, its level
//! and its colour temperature. Ported from Tetera's simulator (`optics.rs`, `light.rs`).

use tetera_core::{Error, Result};
use tetera_hal::illumination::LightState;

/// The colour temperature a light gives when its state sets none, K.
pub const DEFAULT_KELVIN: f64 = 3_200.0;

/// Red's, green's and blue's middle wavelengths, µm.
const WAVELENGTHS: [f64; 3] = [0.610, 0.540, 0.465];

/// The light: how bright, how warm, how even.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// The irradiance through bare glass at the field's middle, in photoelectrons a ms on a
    /// green site of the sensor of quantum efficiency 1.
    pub intensity: f32,
    /// Its colour temperature, K.
    pub colour_temperature: f32,
    /// How uneven the field is: the largest difference from even, as a share.
    pub unevenness: f32,
}

impl Default for Light {
    /// 1,000 photoelectrons a ms, at 3,200 K, 5 % uneven: Tetera's.
    fn default() -> Self {
        Self {
            intensity: 1_000.0,
            colour_temperature: DEFAULT_KELVIN as f32,
            unevenness: 0.05,
        }
    }
}

impl Light {
    /// The colour temperatures taken, K.
    pub const KELVINS: std::ops::RangeInclusive<f32> = 1_000.0..=20_000.0;
    /// The most intensity taken, photoelectrons a ms.
    pub const MOST_INTENSITY: f32 = 1e7;

    /// None: the field is dark.
    pub const DARK: Light = Light {
        intensity: 0.0,
        colour_temperature: DEFAULT_KELVIN as f32,
        unevenness: 0.0,
    };

    /// This light, its fullest, as a channel set as `state` gives it: its level of the
    /// intensity while on, and none while off; at the state's colour temperature where it
    /// sets one, held to [`Light::KELVINS`], and this light's own where it doesn't.
    pub fn as_set(&self, state: &LightState) -> Self {
        let kelvin = state
            .colour_temperature_k
            .map_or(self.colour_temperature, |k| k as f32);
        Self {
            intensity: if state.on {
                self.intensity * state.level.clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
            colour_temperature: kelvin.clamp(*Self::KELVINS.start(), *Self::KELVINS.end()),
            unevenness: self.unevenness,
        }
    }

    /// Whether it is a light the simulator takes: an intensity from 0 to
    /// [`Light::MOST_INTENSITY`], a colour temperature within [`Light::KELVINS`], and an
    /// unevenness from 0 to a half.
    pub fn check(&self) -> Result<()> {
        let fine = (0.0..=Self::MOST_INTENSITY).contains(&self.intensity)
            && Self::KELVINS.contains(&self.colour_temperature)
            && (0.0..=0.5).contains(&self.unevenness);
        if !fine {
            return Err(Error::invalid_argument(format!(
                "a light of {} photoelectrons a ms at {} K, {} uneven: from 0 to {}, from {} K \
                 to {} K, and from 0 to 0.5 uneven",
                self.intensity,
                self.colour_temperature,
                self.unevenness,
                Self::MOST_INTENSITY,
                Self::KELVINS.start(),
                Self::KELVINS.end(),
            )));
        }
        Ok(())
    }

    /// The irradiance at the field's place (`u`, `v`), from −1 to 1 each way, through optical
    /// density `od` in red, green and blue, the objective's corners `vignetting` darker and
    /// the light's colour `warmth`, as [`blackbody`] gives it: photoelectrons a ms at quantum
    /// efficiency 1, in red, green and blue.
    pub fn at(&self, warmth: [f32; 3], vignetting: f32, od: [f32; 3], u: f32, v: f32) -> [f32; 3] {
        self.shaded(warmth, vignetting, 1.0, od, u, v)
    }

    /// [`Light::at`], `shade` of the light let through by the dust on the optics there
    /// (P3.08).
    pub fn shaded(
        &self,
        warmth: [f32; 3],
        vignetting: f32,
        shade: f32,
        od: [f32; 3],
        u: f32,
        v: f32,
    ) -> [f32; 3] {
        let k = self.intensity * unevenness(u, v, self.unevenness) * vignette(u, v, vignetting);
        let k = k * shade;
        std::array::from_fn(|c| k * warmth[c] * 10f32.powf(-od[c]))
    }
}

/// A blackbody's radiance at `kelvin` in red, green and blue, by Planck's law at each
/// channel's middle wavelength, relative to green.
pub fn blackbody(kelvin: f32) -> [f32; 3] {
    // The second radiation constant, hc / k, µm·K.
    const C2: f64 = 14_387.77;
    let planck = |lambda: f64| lambda.powi(-5) / ((C2 / (lambda * f64::from(kelvin))).exp() - 1.0);
    let green = planck(WAVELENGTHS[1]);
    WAVELENGTHS.map(|l| (planck(l) / green) as f32)
}

/// How bright the light is at (`u`, `v`), the field's place from −1 to 1 each way, relative to
/// its middle: a gentle slope and twist, `unevenness` at most.
pub fn unevenness(u: f32, v: f32, unevenness: f32) -> f32 {
    1.0 + unevenness * (0.6 * u - 0.3 * v + 0.1 * u * v)
}

/// The vignetting at (`u`, `v`): `vignetting` darker in the corners, falling as the radius
/// squared.
pub fn vignette(u: f32, v: f32, vignetting: f32) -> f32 {
    1.0 - vignetting * (u * u + v * v) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, tolerance: f32) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn the_lights_colour_temperature_and_its_field() {
        let warm = blackbody(3_200.0);
        let cool = blackbody(6_500.0);
        assert_eq!((warm[1], cool[1]), (1.0, 1.0), "relative to green");
        assert!(warm[0] > 1.3 && warm[2] < 0.6, "warm: {warm:?}");
        assert!(cool[2] > 1.0 && cool[0] < 0.95, "cool: {cool:?}");
        // Hot enough that Planck's −1 matters: worked out on its own.
        let hot = blackbody(20_000.0);
        assert!(
            near(hot[0], 0.673_323, 1e-5) && near(hot[2], 1.593_23, 1e-5),
            "{hot:?}"
        );
        assert_eq!(unevenness(0.0, 0.0, 0.1), 1.0);
        assert!(near(unevenness(1.0, 0.0, 0.1), 1.06, 1e-6));
        assert!(near(unevenness(1.0, -1.0, 0.1), 1.08, 1e-6));
        assert_eq!(vignette(0.0, 0.0, 0.15), 1.0);
        assert!(
            near(vignette(1.0, 1.0, 0.15), 0.85, 1e-6),
            "darker by its vignetting in the corners"
        );
    }

    #[test]
    fn a_place_is_lit_by_where_it_is_and_its_optical_density() {
        let light = Light {
            intensity: 1_000.0,
            colour_temperature: 3_200.0,
            unevenness: 0.1,
        };
        let warmth = [1.4, 1.0, 0.6];
        let od = [0.3, 0.1, 0.0];
        let p = light.at(warmth, 0.2, od, -0.5, 0.5);
        let k = 1_000.0 * (1.0 + 0.1 * (-0.3 - 0.15 - 0.025)) * (1.0 - 0.2 * 0.25);
        for c in 0..3 {
            assert!(
                near(p[c], k * warmth[c] * 10f32.powf(-od[c]), 1e-3),
                "{c}: {p:?}"
            );
        }
        assert_eq!(Light::DARK.at(warmth, 0.2, od, 0.0, 0.0), [0.0; 3]);
    }

    #[test]
    fn a_channels_state_sets_the_light() {
        let full = Light {
            intensity: 2_000.0,
            colour_temperature: 4_000.0,
            unevenness: 0.04,
        };
        let lit = LightState {
            on: true,
            level: 0.5,
            colour_temperature_k: Some(5_000.0),
        };
        assert_eq!(
            full.as_set(&lit),
            Light {
                intensity: 1_000.0,
                colour_temperature: 5_000.0,
                unevenness: 0.04
            }
        );
        let off = LightState { on: false, ..lit };
        assert_eq!(full.as_set(&off).intensity, 0.0, "off, none");
        let plain = LightState {
            colour_temperature_k: None,
            ..lit
        };
        assert_eq!(
            full.as_set(&plain).colour_temperature,
            4_000.0,
            "its own colour, when it sets none"
        );
        let hot = LightState {
            colour_temperature_k: Some(50_000.0),
            ..lit
        };
        assert_eq!(full.as_set(&hot).colour_temperature, 20_000.0, "held");
        assert_eq!(full.as_set(&LightState::OFF).intensity, 0.0);
        full.as_set(&hot).check().unwrap();
    }

    #[test]
    fn a_light_out_of_its_ranges_is_refused() {
        Light::default().check().unwrap();
        Light::DARK.check().unwrap();
        for bad in [
            Light {
                intensity: -1.0,
                ..Light::default()
            },
            Light {
                intensity: f32::NAN,
                ..Light::default()
            },
            Light {
                colour_temperature: 500.0,
                ..Light::default()
            },
            Light {
                unevenness: 0.9,
                ..Light::default()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }
}
