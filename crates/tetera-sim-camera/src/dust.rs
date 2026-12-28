//! Dust on the optics (P3.08): specks on a lens or the sensor's window, out of focus, each a
//! soft shadow fixed on the sensor, the same in every frame wherever the stage is, for a flat
//! field's calibration to find; the dust on the slide, which moves with it, is
//! `tetera-sim-sample`'s.
//!
//! **A speck** is a Gaussian shadow: at `d` sites from its middle it stops
//! `depth × exp(−d² / 2r²)` of the light, its radius `r` from [`SPECK_RADIUS`] of the sensor's
//! shorter side and its depth from [`SPECK_DEPTH`]. Where two overlap, the light they let
//! through multiplies. A camera's specks, at most [`MOST_SPECKS`], come from its seed and
//! its sensor's size ([`specks`]), so the same settings make the same dust.
//!
//! A pixel takes the shadow at its middle's site. The GPU's twin is `tetera-compute`'s
//! `field_light`, in the same order of operations.

use tetera_compute::kernels::sim::MOST_SPECKS as KERNEL_SPECKS;
use tetera_core::{Error, Result};
use tetera_sim_sample::noise::{Seed, hash, unit};

/// The most specks the optics may hold: as many as the GPU's light takes.
pub const MOST_SPECKS: u32 = KERNEL_SPECKS as u32;
/// A speck's radius, its shadow's σ, as a share of the sensor's shorter side: from, to.
pub const SPECK_RADIUS: [f32; 2] = [0.01, 0.04];
/// How much of the light a speck stops at its middle: from, to.
pub const SPECK_DEPTH: [f32; 2] = [0.04, 0.15];

/// The hashes' uses.
const PLACE_X: u32 = 80;
const PLACE_Y: u32 = 81;
const RADIUS: u32 = 82;
const DEPTH: u32 = 83;

/// A speck of dust on the optics, fixed on the sensor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speck {
    /// Its middle on the sensor, sites from its first site's corner, across and down.
    pub centre: (f32, f32),
    /// Its radius, its shadow's σ, sites.
    pub radius: f32,
    /// How much of the light it stops at its middle, 0 to 1.
    pub depth: f32,
}

/// The `count` specks on the optics of a sensor of `sensor` sites, from `seed`: each one's
/// middle anywhere on the sensor.
pub fn specks(seed: u64, count: u32, sensor: (u32, u32)) -> Vec<Speck> {
    let seed = Seed::new(seed);
    let shorter = sensor.0.min(sensor.1) as f32;
    let between = |[low, high]: [f32; 2], t: f32| low + (high - low) * t;
    (0..count)
        .map(|k| {
            let draw = |salt: u32| unit(hash(seed, salt, k as i32, 0, 0));
            Speck {
                centre: (
                    draw(PLACE_X) * sensor.0 as f32,
                    draw(PLACE_Y) * sensor.1 as f32,
                ),
                radius: between(SPECK_RADIUS, draw(RADIUS)) * shorter,
                depth: between(SPECK_DEPTH, draw(DEPTH)),
            }
        })
        .collect()
}

/// Whether `specks` are dust the optics can hold: [`MOST_SPECKS`] at most, each of a
/// radius above 0 and a depth from 0 to 1, at a place that is a number.
pub fn check(specks: &[Speck]) -> Result<()> {
    let fine = specks.iter().all(|s| {
        s.centre.0.is_finite()
            && s.centre.1.is_finite()
            && s.radius.is_finite()
            && s.radius > 0.0
            && (0.0..=1.0).contains(&s.depth)
    });
    if specks.len() > MOST_SPECKS as usize || !fine {
        return Err(Error::invalid_argument(format!(
            "{} specks of dust on the optics: at most {MOST_SPECKS}, each of a radius above 0 \
             and a depth from 0 to 1",
            specks.len()
        )));
    }
    Ok(())
}

/// The share of the light `specks` let through at the site (`x`, `y`): 1 where there are
/// none.
pub fn shade(specks: &[Speck], (x, y): (f32, f32)) -> f32 {
    let mut through = 1.0f32;
    for s in specks {
        let dx = (x - s.centre.0) / s.radius;
        let dy = (y - s.centre.1) / s.radius;
        through *= 1.0 - s.depth * (-0.5 * (dx * dx + dy * dy)).exp();
    }
    through
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cameras_specks_are_its_seeds_on_its_sensor() {
        let dust = specks(3, 12, (1_600, 1_200));
        assert_eq!(dust.len(), 12);
        assert_eq!(dust, specks(3, 12, (1_600, 1_200)), "the same each time");
        assert_ne!(dust, specks(4, 12, (1_600, 1_200)));
        for s in &dust {
            assert!((0.0..1_600.0).contains(&s.centre.0) && (0.0..1_200.0).contains(&s.centre.1));
            assert!((12.0..=48.0).contains(&s.radius), "{s:?}");
            assert!((SPECK_DEPTH[0]..=SPECK_DEPTH[1]).contains(&s.depth));
        }
        assert!(specks(3, 0, (1_600, 1_200)).is_empty());
        check(&dust).unwrap();
    }

    #[test]
    fn a_specks_shadow_is_deepest_at_its_middle() {
        let s = Speck {
            centre: (100.0, 50.0),
            radius: 10.0,
            depth: 0.2,
        };
        assert!((shade(&[s], (100.0, 50.0)) - 0.8).abs() < 1e-6);
        assert!(shade(&[s], (110.0, 50.0)) > shade(&[s], (105.0, 50.0)));
        assert!((shade(&[s], (200.0, 50.0)) - 1.0).abs() < 1e-6);
        assert!(
            (shade(&[s, s], (100.0, 50.0)) - 0.64).abs() < 1e-6,
            "they multiply"
        );
        assert_eq!(shade(&[], (100.0, 50.0)), 1.0);
    }

    #[test]
    fn dust_the_optics_cant_hold_is_refused() {
        let s = Speck {
            centre: (1.0, 1.0),
            radius: 1.0,
            depth: 0.5,
        };
        assert!(check(&vec![s; MOST_SPECKS as usize]).is_ok());
        assert!(check(&vec![s; MOST_SPECKS as usize + 1]).is_err());
        for bad in [
            Speck { radius: 0.0, ..s },
            Speck { depth: 1.5, ..s },
            Speck {
                centre: (f32::NAN, 0.0),
                ..s
            },
        ] {
            assert!(check(&[bad]).is_err(), "{bad:?}");
        }
    }
}
