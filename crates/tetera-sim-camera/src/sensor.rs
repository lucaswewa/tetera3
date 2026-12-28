//! The sensor (ADR-0016): the field's light turned into a raw frame. Each pixel sees its
//! colour of an RGGB mosaic through its quantum efficiency; photoelectrons and dark current
//! arrive as Poisson counts, read noise adds a Gaussian; the well fills; the gain and the
//! black level map electrons to counts, 12 significant bits in 16-bit words, 16, or 8.
//!
//! **Binning** sums its sites' light and charge, as a sensor binning on the chip does; a
//! binning that averages divides the sum by the sites it averages, as bright as one site with
//! less noise.
//!
//! **The noise** comes from integer hashes of the seed, the pixel and the frame's number
//! ([`tetera_sim_sample::noise`]), so a frame repeats exactly from its seed.
//!
//! **Its fixed pattern and crosstalk,** for calibration to find: each pixel's offset and
//! response, hot pixels, from the seed and the same in every frame; and each colour of the
//! mosaic seeing a row of a matrix of the light's red, green and blue. The defaults are
//! ideal: none, and the identity.
//!
//! Ported from Tetera's simulator (`sensor.rs`); 16 bits and the binning that averages are
//! new.

use crate::field::Field;
use rayon::prelude::*;
use std::time::Duration;
use tetera_core::frame::BayerPattern;
use tetera_core::{Error, Result};
use tetera_sim_sample::noise::{Seed, hash, unit};

/// The sensor's physics, per site.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorModel {
    /// Quantum efficiency in red, green and blue.
    pub quantum_efficiency: [f32; 3],
    /// The full well, electrons.
    pub full_well: f32,
    /// Read noise, electrons rms.
    pub read_noise: f32,
    /// Dark current, electrons a second.
    pub dark_current: f32,
    /// The black level, in 12-bit counts.
    pub black_level: u16,
    /// Electrons a 12-bit count at a gain of 1.
    pub electrons_per_count: f32,
    /// What differs from pixel to pixel, the same in every frame.
    pub fixed: FixedPattern,
    /// Each colour of the mosaic's row, red, green and blue: the light's red, green and blue
    /// it sees.
    pub crosstalk: [[f32; 3]; 3],
}

/// No crosstalk: each colour sees its own light.
pub const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// A sensor's fixed pattern: what differs from pixel to pixel, the same in every frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FixedPattern {
    /// Each site's offset, a Gaussian's σ, electrons.
    pub offset: f32,
    /// Each site's response, a Gaussian's σ about 1.
    pub response: f32,
    /// The share of its sites that are hot.
    pub hot_fraction: f32,
    /// A hot site's dark current, electrons a second, besides the sensor's own.
    pub hot_dark_current: f32,
}

impl FixedPattern {
    /// None: every site alike.
    pub const NONE: FixedPattern = FixedPattern {
        offset: 0.0,
        response: 0.0,
        hot_fraction: 0.0,
        hot_dark_current: 0.0,
    };

    /// Whether it draws nothing: no offsets, no responses and no hot sites, whatever a hot
    /// site's dark current would be.
    pub fn is_none(&self) -> bool {
        self.offset == 0.0 && self.response == 0.0 && self.hot_fraction == 0.0
    }
}

impl Default for SensorModel {
    /// A back-illuminated sensor of 2.4 µm sites, as the MIChrome 20's is: Tetera's.
    fn default() -> Self {
        Self {
            quantum_efficiency: [0.45, 0.62, 0.42],
            full_well: 15_000.0,
            read_noise: 2.2,
            dark_current: 0.5,
            black_level: 100,
            electrons_per_count: 3.76,
            fixed: FixedPattern::NONE,
            crosstalk: IDENTITY,
        }
    }
}

impl SensorModel {
    /// The same sensor without noise: no read noise, no dark current and no fixed pattern.
    /// Its light still comes in Poisson counts.
    pub fn quiet(self) -> Self {
        Self {
            read_noise: 0.0,
            dark_current: 0.0,
            fixed: FixedPattern::NONE,
            ..self
        }
    }
}

/// How a frame is exposed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exposure {
    /// How long.
    pub time: Duration,
    /// The gain, 1 or more.
    pub gain: f32,
    /// Significant bits: 12 or 16 in 16-bit words, or 8.
    pub bits: u8,
    /// Sites to a pixel, across and down: their light and charge summed.
    pub binning: (u32, u32),
    /// How many of those the pixel's value is the mean of, rather than the sum: 1 for a sum.
    pub averaged: u32,
}

impl Exposure {
    /// Whether it is one the sensor takes: a gain of 1 or more, 8, 12 or 16 bits, a site to a
    /// pixel or more, and no more averaged than binned.
    pub fn check(&self) -> Result<()> {
        let (bx, by) = self.binning;
        if !(self.gain.is_finite() && self.gain >= 1.0)
            || !matches!(self.bits, 8 | 12 | 16)
            || bx == 0
            || by == 0
            || self.averaged == 0
            || self.averaged > bx * by
        {
            return Err(Error::invalid_argument(format!(
                "a gain of {}, {} bits, binned {bx} × {by}, {} averaged: a gain of 1 or more, \
                 8, 12 or 16 bits, binned 1 or more, and no more averaged than binned",
                self.gain, self.bits, self.averaged
            )));
        }
        Ok(())
    }

    /// The sites to a pixel.
    pub fn area(&self) -> u32 {
        self.binning.0 * self.binning.1
    }

    /// The largest count it gives.
    pub fn most(&self) -> u16 {
        match self.bits {
            8 => 255,
            12 => 4_095,
            _ => u16::MAX,
        }
    }
}

/// The colour of pixel (`col`, `row`) of an RGGB mosaic: 0 red, 1 green, 2 blue.
pub fn bayer(col: u32, row: u32) -> usize {
    match (row % 2, col % 2) {
        (0, 0) => 0,
        (1, 1) => 2,
        _ => 1,
    }
}

const SHOT: u32 = 40;
const READ: u32 = 41;
const OFFSET: u32 = 50;
const RESPONSE: u32 = 51;
const HOT: u32 = 52;

/// A uniform draw in (0, 1] for pixel (`col`, `row`) of frame `frame`, the `k`th for `salt`.
fn draw(seed: Seed, salt: u32, col: u32, row: u32, frame: u64, k: u32) -> f32 {
    let h = hash(
        seed,
        salt.wrapping_add(k << 8) ^ (frame >> 32) as u32,
        col as i32,
        row as i32,
        frame as u32 as i32,
    );
    1.0 - unit(h)
}

/// A standard normal draw, by Box–Muller.
fn normal(seed: Seed, salt: u32, col: u32, row: u32, frame: u64) -> f32 {
    let (u1, u2) = (
        draw(seed, salt, col, row, frame, 0),
        draw(seed, salt, col, row, frame, 1),
    );
    (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
}

/// The largest mean drawn by inversion; above it, a Gaussian of the same mean and variance.
pub const POISSON_EXACT: f32 = 16.0;

/// A Poisson draw of mean `mean`: by inversion for a small mean, by a Gaussian above.
fn poisson(seed: Seed, col: u32, row: u32, frame: u64, mean: f32) -> f32 {
    if mean <= 0.0 {
        return 0.0;
    }
    if mean > POISSON_EXACT {
        return (mean + mean.sqrt() * normal(seed, SHOT, col, row, frame))
            .round()
            .max(0.0);
    }
    let u = draw(seed, SHOT + 1, col, row, frame, 0);
    let mut p = (-mean).exp();
    let mut cumulative = p;
    let mut k = 0.0;
    while u > cumulative && k < 64.0 {
        k += 1.0;
        p *= mean / k;
        cumulative += p;
    }
    k
}

/// The fixed pattern of a pixel of `binning` sites from site (`col`, `row`): their offsets
/// summed, electrons; their responses' mean; and their hot sites' dark current summed,
/// electrons a second.
pub fn fixed_at(
    pattern: &FixedPattern,
    seed: Seed,
    col: u32,
    row: u32,
    binning: (u32, u32),
) -> (f32, f32, f32) {
    if pattern.is_none() {
        return (0.0, 1.0, 0.0);
    }
    let (bx, by) = binning;
    let (mut offset, mut response, mut hot) = (0.0f32, 0.0f32, 0.0f32);
    for j in 0..by {
        for i in 0..bx {
            let (c, r) = (col + i, row + j);
            offset += pattern.offset * normal(seed, OFFSET, c, r, 0);
            response += 1.0 + pattern.response * normal(seed, RESPONSE, c, r, 0);
            if unit(hash(seed, HOT, c as i32, r as i32, 0)) < pattern.hot_fraction {
                hot += pattern.hot_dark_current;
            }
        }
    }
    (offset, response / (bx * by) as f32, hot)
}

/// The light a pixel of colour `colour` sees of `rgb`, through its colour's row of
/// `crosstalk`.
pub fn seen(crosstalk: &[[f32; 3]; 3], rgb: [f32; 3], colour: usize) -> f32 {
    let m = crosstalk[colour];
    m[0] * rgb[0] + m[1] * rgb[1] + m[2] * rgb[2]
}

/// One pixel's count: `irradiance` in its colour `colour`, photoelectrons a ms at quantum
/// efficiency 1 summed over its sites, from `model`, exposed as `exposure`. (`col`, `row`)
/// is its first site on the sensor, which its noise and fixed pattern come from.
#[allow(clippy::too_many_arguments)]
pub fn pixel(
    model: &SensorModel,
    exposure: &Exposure,
    seed: Seed,
    frame: u64,
    col: u32,
    row: u32,
    colour: usize,
    irradiance: f32,
) -> u16 {
    let area = exposure.area() as f32;
    let ms = exposure.time.as_secs_f32() * 1e3;
    let (offset, response, hot) = fixed_at(&model.fixed, seed, col, row, exposure.binning);
    let mean = irradiance * model.quantum_efficiency[colour] * response * ms
        + (model.dark_current * area + hot) * ms * 1e-3;
    let electrons = poisson(seed, col, row, frame, mean)
        + offset
        + model.read_noise * area.sqrt() * normal(seed, READ, col, row, frame);
    // Read noise may take a dark pixel below its black level; only the well has a limit.
    let well = electrons.min(model.full_well * area) / exposure.averaged as f32;
    let counts = f32::from(model.black_level) + well * exposure.gain / model.electrons_per_count;
    match exposure.bits {
        8 => (counts.round().clamp(0.0, 4_095.0) as u16) >> 4,
        12 => counts.round().clamp(0.0, 4_095.0) as u16,
        _ => (counts * 16.0).round().clamp(0.0, 65_535.0) as u16,
    }
}

/// Where `pattern`'s first site falls in an RGGB tile.
pub fn offset(pattern: BayerPattern) -> (u32, u32) {
    match pattern {
        BayerPattern::Rggb => (0, 0),
        BayerPattern::Grbg => (1, 0),
        BayerPattern::Gbrg => (0, 1),
        BayerPattern::Bggr => (1, 1),
    }
}

/// A raw frame, row by row, from `field`'s irradiance in red, green and blue, a site's worth
/// at each pixel: each pixel its colour of the mosaic `pattern` from the frame's first pixel,
/// its sites' light summed, through `model`. The frame's first pixel's first site is site
/// `first` of the sensor, and each pixel's sites follow on, as the exposure bins them: its
/// noise and fixed pattern come from them, so a part of the sensor is the whole's there.
#[allow(clippy::too_many_arguments)]
pub fn expose(
    field: &Field,
    model: &SensorModel,
    exposure: &Exposure,
    pattern: BayerPattern,
    seed: u64,
    frame: u64,
    first: (u32, u32),
) -> Result<Vec<u16>> {
    exposure.check()?;
    let (width, height) = (field.width, field.height);
    if field.rgb.len() != width as usize * height as usize {
        return Err(Error::invalid_argument(format!(
            "a field of {} pixels for a {width} × {height} frame",
            field.rgb.len()
        )));
    }
    let seed = Seed::new(seed);
    let area = exposure.area() as f32;
    let (bx, by) = exposure.binning;
    let (px, py) = offset(pattern);
    Ok((0..field.rgb.len())
        .into_par_iter()
        .map(|k| {
            let (col, row) = ((k % width as usize) as u32, (k / width as usize) as u32);
            let colour = bayer(col + px, row + py);
            pixel(
                model,
                exposure,
                seed,
                frame,
                first.0 + col * bx,
                first.1 + row * by,
                colour,
                seen(&model.crosstalk, field.rgb[k], colour) * area,
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGGB: BayerPattern = BayerPattern::Rggb;

    fn exposure(ms: u64, gain: f32, bits: u8) -> Exposure {
        Exposure {
            time: Duration::from_millis(ms),
            gain,
            bits,
            binning: (1, 1),
            averaged: 1,
        }
    }

    fn even(rgb: [f32; 3], width: u32, height: u32) -> Field {
        Field {
            width,
            height,
            rgb: vec![rgb; (width * height) as usize],
        }
    }

    fn expose_even(
        model: &SensorModel,
        e: &Exposure,
        rgb: [f32; 3],
        n: u32,
        seed: u64,
        frame: u64,
    ) -> Vec<u16> {
        expose(&even(rgb, n, n), model, e, RGGB, seed, frame, (0, 0)).unwrap()
    }

    #[test]
    fn the_mosaic_is_rggb() {
        assert_eq!(
            [
                bayer(0, 0),
                bayer(1, 0),
                bayer(0, 1),
                bayer(1, 1),
                bayer(2, 2),
                bayer(3, 5)
            ],
            [0, 1, 1, 2, 0, 2]
        );
    }

    #[test]
    fn an_exposure_is_checked() {
        for bad in [
            exposure(1, 0.5, 12),
            exposure(1, f32::NAN, 12),
            exposure(1, 1.0, 10),
            Exposure {
                binning: (0, 1),
                ..exposure(1, 1.0, 12)
            },
            Exposure {
                averaged: 0,
                ..exposure(1, 1.0, 12)
            },
            Exposure {
                averaged: 5,
                binning: (2, 2),
                ..exposure(1, 1.0, 12)
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        for bits in [8, 12, 16] {
            exposure(1, 1.0, bits).check().unwrap();
        }
        let short = Field {
            width: 2,
            height: 2,
            rgb: vec![[0.0; 3]; 3],
        };
        let e = exposure(1, 1.0, 12);
        assert!(expose(&short, &SensorModel::default(), &e, RGGB, 1, 0, (0, 0)).is_err());
    }

    /// The mean and variance of 256 × 256 pixels' of one colour, lit evenly.
    fn statistics(model: &SensorModel, e: &Exposure, irradiance: f32, colour: usize) -> (f64, f64) {
        let n = 256u32;
        let raw = expose_even(model, e, [irradiance; 3], n, 7, 3);
        let values: Vec<f64> = (0..n * n)
            .filter(|k| bayer(k % n, k / n) == colour)
            .map(|k| f64::from(raw[k as usize]))
            .collect();
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        let var =
            values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (values.len() - 1) as f64;
        (mean, var)
    }

    #[test]
    fn noise_matches_the_model_in_mean_and_variance() {
        let m = SensorModel::default();
        for (irradiance, ms, gain, colour) in [
            (100.0f32, 10u64, 1.0f32, 1usize),
            (100.0, 10, 4.0, 0),
            (1.0, 2, 1.0, 2),
            (0.0, 50, 2.0, 1),
            (500.0, 20, 1.0, 1),
        ] {
            let e = exposure(ms, gain, 12);
            let t = ms as f64;
            let electrons = f64::from(irradiance) * f64::from(m.quantum_efficiency[colour]) * t
                + f64::from(m.dark_current) * t * 1e-3;
            let k = f64::from(gain / m.electrons_per_count);
            // Poisson's variance is its mean; read noise adds its square; counts round.
            let mean = f64::from(m.black_level) + electrons * k;
            let var = (electrons + f64::from(m.read_noise).powi(2)) * k * k + 1.0 / 12.0;
            let (got_mean, got_var) = statistics(&m, &e, irradiance, colour);
            assert!(
                (got_mean - mean).abs() < 0.02 * mean.max(1.0) + 0.1,
                "{irradiance} {ms} ms ×{gain}: mean {got_mean} against {mean}"
            );
            assert!(
                (got_var - var).abs() < 0.08 * var + 0.1,
                "{irradiance} {ms} ms ×{gain}: variance {got_var} against {var}"
            );
        }
    }

    #[test]
    fn small_counts_are_poisson_and_large_ones_gaussian() {
        let s = Seed::new(5);
        for mean in [0.5f32, 3.0, 12.0, POISSON_EXACT + 0.5, 400.0] {
            let draws: Vec<f64> = (0..40_000)
                .map(|k| f64::from(poisson(s, k % 200, k / 200, 9, mean)))
                .collect();
            let m = draws.iter().sum::<f64>() / draws.len() as f64;
            let v = draws.iter().map(|d| (d - m).powi(2)).sum::<f64>() / (draws.len() - 1) as f64;
            let mean = f64::from(mean);
            assert!(
                (m - mean).abs() < 0.03 * mean + 0.02 && (v - mean).abs() < 0.06 * mean + 0.05,
                "{mean}: {m}, {v}"
            );
            assert!(
                draws.iter().all(|d| *d >= 0.0 && d.fract() == 0.0),
                "whole counts"
            );
        }
        assert_eq!(poisson(s, 0, 0, 0, 0.0), 0.0);
        assert_eq!(poisson(s, 0, 0, 0, -1.0), 0.0);
    }

    #[test]
    fn the_well_fills_and_the_counts_end_at_their_bits() {
        let m = SensorModel::default();
        let bright = [1e9f32; 3];
        let raw = expose_even(&m, &exposure(10, 1.0, 12), bright, 2, 1, 0);
        let full = (f32::from(m.black_level) + m.full_well / m.electrons_per_count).round() as u16;
        assert_eq!(raw, vec![full; 4], "a full well");
        let gained = expose_even(&m, &exposure(10, 16.0, 12), bright, 2, 1, 0);
        assert_eq!(gained, vec![4_095; 4], "12 bits at most");
        let eight = expose_even(&m, &exposure(10, 16.0, 8), bright, 2, 1, 0);
        assert_eq!(eight, vec![255; 4], "8 bits");
        let sixteen = expose_even(&m, &exposure(10, 16.0, 16), bright, 2, 1, 0);
        assert_eq!(sixteen, vec![65_535; 4], "16 bits");
        let quiet = m.quiet();
        let dark = expose_even(&quiet, &exposure(10, 1.0, 12), [0.0; 3], 2, 1, 0);
        assert_eq!(dark, vec![m.black_level; 4], "the black level in the dark");
        let dark16 = expose_even(&quiet, &exposure(10, 1.0, 16), [0.0; 3], 2, 1, 0);
        assert_eq!(dark16, vec![16 * m.black_level; 4], "16 times finer");
        // At 16 bits, sixteen times the counts of 12, to the rounding.
        let (a, _) = statistics(&quiet, &exposure(10, 1.0, 12), 30.0, 1);
        let (b, _) = statistics(&quiet, &exposure(10, 1.0, 16), 30.0, 1);
        assert!((b / a - 16.0).abs() < 0.05, "{a} then {b}");
    }

    #[test]
    fn binning_sums_its_sites_light_and_charge_or_averages_them() {
        let m = SensorModel::default().quiet();
        let one = exposure(10, 1.0, 12);
        let two = Exposure {
            binning: (2, 2),
            ..one
        };
        let (a, _) = statistics(&m, &one, 20.0, 1);
        let (b, _) = statistics(&m, &two, 20.0, 1);
        let black = f64::from(m.black_level);
        assert!(
            ((b - black) / (a - black) - 4.0).abs() < 0.05,
            "four sites' light: {a} then {b}"
        );
        let mean = Exposure { averaged: 4, ..two };
        let (c, cv) = statistics(&m, &mean, 20.0, 1);
        let (_, av) = statistics(&m, &one, 20.0, 1);
        assert!(
            ((c - black) / (a - black) - 1.0).abs() < 0.02,
            "{a} then {c}"
        );
        assert!(cv < 0.5 * av, "less noise: {cv} against {av}");
        // Two across and one down: twice the light.
        let wide = Exposure {
            binning: (2, 1),
            ..one
        };
        let (d, _) = statistics(&m, &wide, 20.0, 1);
        assert!(
            ((d - black) / (a - black) - 2.0).abs() < 0.05,
            "{a} then {d}"
        );
    }

    #[test]
    fn dark_current_grows_with_the_exposure_and_the_binning() {
        let m = SensorModel {
            read_noise: 0.0,
            dark_current: 50.0,
            ..SensorModel::default()
        };
        let black = f64::from(m.black_level);
        let k = f64::from(m.electrons_per_count);
        for (secs, binning, electrons) in [(1u64, 1u32, 50.0), (4, 1, 200.0), (2, 2, 400.0)] {
            let e = Exposure {
                time: Duration::from_secs(secs),
                binning: (binning, binning),
                ..exposure(0, 1.0, 12)
            };
            let (mean, _) = statistics(&m, &e, 0.0, 1);
            assert!(
                ((mean - black) * k - electrons).abs() < 0.03 * electrons,
                "{secs} s binned {binning}: {mean} counts, {electrons} e⁻ expected"
            );
        }
    }

    #[test]
    fn a_frame_repeats_from_its_seed_and_differs_by_its_number() {
        let m = SensorModel::default();
        let field = even([200.0, 300.0, 150.0], 8, 8);
        let e = exposure(5, 2.0, 12);
        let at = |seed, frame| expose(&field, &m, &e, RGGB, seed, frame, (0, 0)).unwrap();
        let a = at(11, 4);
        assert_eq!(a, at(11, 4));
        assert_ne!(a, at(11, 5), "the next frame's noise");
        assert_ne!(a, at(12, 4), "another seed");
        // Each of the high bits: 8 << 32 is one the salts' own bits share.
        for high in [1u64 << 40, 8 << 32] {
            assert_ne!(a, at(11, 4 + high), "a frame number's high bits, {high:#x}");
        }
        // A part of the sensor is the whole's there, noise and all.
        let whole = expose(
            &even([200.0, 300.0, 150.0], 8, 8),
            &m,
            &e,
            RGGB,
            11,
            4,
            (0, 0),
        )
        .unwrap();
        let part = expose(
            &even([200.0, 300.0, 150.0], 4, 2),
            &m,
            &e,
            RGGB,
            11,
            4,
            (2, 4),
        )
        .unwrap();
        for (k, v) in part.iter().enumerate() {
            let (c, r) = (k % 4 + 2, k / 4 + 4);
            assert_eq!(*v, whole[r * 8 + c], "({c}, {r})");
        }
    }

    /// The fixed pattern a fresh instrument has: σ 3 electrons of offset, 1 % of response,
    /// and hot sites, here 1 in 200 so a small frame has some.
    fn fresh() -> FixedPattern {
        FixedPattern {
            offset: 3.0,
            response: 0.01,
            hot_fraction: 0.005,
            hot_dark_current: 40_000.0,
        }
    }

    #[test]
    fn the_fixed_pattern_is_the_seeds_and_the_same_in_every_frame() {
        let seed = Seed::new(11);
        let one = (1, 1);
        assert_eq!(
            fixed_at(&FixedPattern::NONE, seed, 3, 4, one),
            (0.0, 1.0, 0.0)
        );
        let a = fixed_at(&fresh(), seed, 3, 4, one);
        assert_eq!(a, fixed_at(&fresh(), seed, 3, 4, one));
        assert_ne!(
            a,
            fixed_at(&fresh(), Seed::new(12), 3, 4, one),
            "another seed"
        );
        assert_ne!(a, fixed_at(&fresh(), seed, 4, 4, one), "another site");
        // Each site's response about 1, σ 1 %; its offset about 0, σ 3 electrons.
        let n = 128u32;
        let all: Vec<(f32, f32, f32)> = (0..n * n)
            .map(|k| fixed_at(&fresh(), seed, k % n, k / n, one))
            .collect();
        let spread = |f: &dyn Fn(&(f32, f32, f32)) -> f32| {
            let m = all.iter().map(|x| f64::from(f(x))).sum::<f64>() / all.len() as f64;
            let v = all
                .iter()
                .map(|x| (f64::from(f(x)) - m).powi(2))
                .sum::<f64>()
                / all.len() as f64;
            (m, v.sqrt())
        };
        let (m, s) = spread(&|x| x.1);
        assert!(
            (m - 1.0).abs() < 1e-3 && (s - 0.01).abs() < 1e-3,
            "{m}, {s}"
        );
        let (m, s) = spread(&|x| x.0);
        assert!(m.abs() < 0.1 && (s - 3.0).abs() < 0.1, "{m}, {s}");
        let hot = all.iter().filter(|x| x.2 > 0.0).count() as f64 / all.len() as f64;
        assert!((hot - 0.005).abs() < 0.0015, "{hot}");
        // Binned 2 × 2 from site (6, 8): its four sites' offsets and hot sites summed, their
        // responses' mean.
        let quad: Vec<_> = [(6, 8), (7, 8), (6, 9), (7, 9)]
            .iter()
            .map(|&(c, r)| fixed_at(&fresh(), seed, c, r, one))
            .collect();
        let (o, r, h) = fixed_at(&fresh(), seed, 6, 8, (2, 2));
        assert!((o - quad.iter().map(|q| q.0).sum::<f32>()).abs() < 1e-4);
        assert!((r - quad.iter().map(|q| q.1).sum::<f32>() / 4.0).abs() < 1e-6);
        assert_eq!(h, quad.iter().map(|q| q.2).sum::<f32>());
    }

    #[test]
    fn a_pixels_fixed_pattern_is_its_own_draws_of_the_seed() {
        // Each part from its own salt, at frame 0: what a GPU's twin draws too.
        let seed = Seed::new(17);
        let p = fresh();
        for (c, r) in [(0u32, 0u32), (5, 9), (31, 2), (100, 77)] {
            let (offset, response, hot) = fixed_at(&p, seed, c, r, (1, 1));
            assert_eq!(offset, p.offset * normal(seed, OFFSET, c, r, 0));
            assert_eq!(response, 1.0 + p.response * normal(seed, RESPONSE, c, r, 0));
            let is_hot = unit(hash(seed, HOT, c as i32, r as i32, 0)) < p.hot_fraction;
            assert_eq!(hot, if is_hot { p.hot_dark_current } else { 0.0 });
        }
    }

    #[test]
    fn each_part_of_the_fixed_pattern_shows_on_its_own() {
        let seed = Seed::new(13);
        let parts = [
            FixedPattern {
                offset: 3.0,
                ..FixedPattern::NONE
            },
            FixedPattern {
                response: 0.1,
                ..FixedPattern::NONE
            },
            FixedPattern {
                hot_fraction: 0.05,
                hot_dark_current: 40_000.0,
                ..FixedPattern::NONE
            },
        ];
        for part in parts {
            let differ = (0..32 * 32u32)
                .filter(|k| fixed_at(&part, seed, k % 32, k / 32, (1, 1)) != (0.0, 1.0, 0.0))
                .count();
            assert!(differ > 20, "{part:?}: {differ} sites differ");
        }
        // A site's response scales its light: its green pixels brighter where it is higher.
        let model = SensorModel {
            fixed: parts[1],
            ..SensorModel::default().quiet()
        };
        let raw = expose_even(&model, &exposure(10, 1.0, 12), [400.0; 3], 64, 13, 0);
        let (x, y): (Vec<f64>, Vec<f64>) = (0..64 * 64u32)
            .filter(|k| bayer(k % 64, k / 64) == 1)
            .map(|k| {
                let response = fixed_at(&model.fixed, seed, k % 64, k / 64, (1, 1)).1;
                (f64::from(response), f64::from(raw[k as usize]))
            })
            .unzip();
        let n = x.len() as f64;
        let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
        let cov: f64 = x.iter().zip(&y).map(|(a, b)| (a - mx) * (b - my)).sum();
        let vx: f64 = x.iter().map(|a| (a - mx).powi(2)).sum();
        let vy: f64 = y.iter().map(|b| (b - my).powi(2)).sum();
        let r = cov / (vx * vy).sqrt();
        assert!(r > 0.9, "the counts' correlation with the response: {r}");
    }

    #[test]
    fn dark_frames_show_the_fixed_pattern() {
        let m = SensorModel {
            fixed: fresh(),
            ..SensorModel::default()
        };
        let (w, h) = (64u32, 48u32);
        let e = exposure(10, 1.0, 12);
        let dark = even([0.0; 3], w, h);
        let frames: Vec<Vec<u16>> = (0..64)
            .map(|f| expose(&dark, &m, &e, RGGB, 5, f, (0, 0)).unwrap())
            .collect();
        let seed = Seed::new(5);
        let mut means = Vec::new();
        for k in 0..(w * h) as usize {
            let (col, row) = (k as u32 % w, k as u32 / w);
            let values: Vec<f64> = frames.iter().map(|f| f64::from(f[k])).collect();
            let mean = values.iter().sum::<f64>() / 64.0;
            let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 63.0).sqrt();
            let (offset, _, hot) = fixed_at(&m.fixed, seed, col, row, (1, 1));
            let electrons = f64::from(offset) + f64::from(m.dark_current + hot) * 10e-3;
            let want = f64::from(m.black_level) + electrons / f64::from(m.electrons_per_count);
            // Four standard errors, and a little for the rounding of a quiet pixel.
            assert!(
                (mean - want).abs() <= 4.0 * sd / 8.0 + 0.05,
                "({col}, {row}): {mean} against {want}, σ {sd}"
            );
            means.push((mean, hot > 0.0));
        }
        // The hot ones are the brightest.
        let hot = means.iter().filter(|(_, h)| *h).count();
        assert!(hot > 0);
        means.sort_by(|a, b| b.0.total_cmp(&a.0));
        assert!(means[..hot].iter().all(|(_, h)| *h), "the hot ones first");
    }

    #[test]
    fn each_colour_sees_its_row_of_the_crosstalk() {
        let m = [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]];
        let red = [100.0f32, 0.0, 0.0];
        assert!((seen(&m, red, 0) - 82.0).abs() < 1e-4, "a red pixel");
        assert!((seen(&m, red, 1) - 8.0).abs() < 1e-4, "a green pixel");
        assert!((seen(&m, red, 2) - 3.0).abs() < 1e-4, "a blue pixel");
        let white = [50.0f32; 3];
        for colour in 0..3 {
            assert!(
                (seen(&m, white, colour) - 50.0).abs() < 1e-4,
                "white stays white"
            );
        }
        // The identity changes nothing, to the bit.
        let rgb = [123.456f32, 7.89, 0.001];
        for colour in 0..3 {
            assert_eq!(seen(&IDENTITY, rgb, colour), rgb[colour]);
        }
        // Through a frame: a red field's green pixels see 8 % of it, its red ones 82 %.
        let model = SensorModel {
            crosstalk: m,
            ..SensorModel::default().quiet()
        };
        let e = exposure(10, 1.0, 12);
        let black = f64::from(model.black_level);
        let raw = expose_even(&model, &e, [100.0, 0.0, 0.0], 64, 7, 3);
        let mean = |colour: usize| {
            let v: Vec<f64> = (0..64 * 64u32)
                .filter(|k| bayer(k % 64, k / 64) == colour)
                .map(|k| f64::from(raw[k as usize]) - black)
                .collect();
            v.iter().sum::<f64>() / v.len() as f64
        };
        let qe = model.quantum_efficiency;
        let (r, g) = (mean(0) / f64::from(qe[0]), mean(1) / f64::from(qe[1]));
        assert!((g / r - 0.08 / 0.82).abs() < 0.005, "{r} {g}");
    }
}
