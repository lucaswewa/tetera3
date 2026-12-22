//! A frame's levels (ADR-0016): the heights of the specimen's lower face its field is drawn
//! at, so that each pixel's blur comes from its own distance to focus where the slide is
//! tilted or bowed, and the focal plane so tilted against it.
//!
//! The blur that varies across a frame is drawn as a blend of blurs that don't, after Nagy
//! and O'Leary (1998): the field is drawn as if the specimen were flat at each of a few
//! heights, a quarter of the depth of field apart, that cover the surface under the frame;
//! each pixel takes the two levels either side of its own height, weighted linearly. The
//! weights are hat functions on the levels, which sum to one at every height between the
//! first and the last. A flat specimen is one level, unweighted.
//!
//! Ported from Tetera's simulator (`levels.rs`), with its tests; the most levels a frame
//! takes is new.

use crate::field::{Framing, Motion};
use crate::optics::Optics;
use rayon::prelude::*;
use tetera_sim_sample::Surface;

/// The levels apart, as a share of the depth of field.
pub const STEP: f64 = 0.25;

/// The most levels a frame is drawn at: a steeper surface under a frame, or one it sweeps
/// across moving fast, takes them further apart.
pub const MOST: u32 = 32;

/// The heights a frame is drawn at: `count` of them, `step` µm apart from `first`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// The lowest, µm above the slide's plane at the surface's pivot.
    pub first: f64,
    /// From one to the next, µm.
    pub step: f64,
    /// How many: 1 for a flat specimen.
    pub count: u32,
}

impl Levels {
    /// One level, at 0: a flat specimen's.
    pub fn flat(step: f64) -> Self {
        Self {
            first: 0.0,
            step,
            count: 1,
        }
    }

    /// The levels that cover `surface` under the frame `framing` lays out through `optics`,
    /// the stage moving as `motion` says over it: from the surface's least height there to
    /// its greatest, a quarter of the depth of field apart, or as far apart as [`MOST`]
    /// levels need.
    pub fn for_frame(
        surface: &Surface,
        optics: &Optics,
        framing: &Framing,
        motion: &Motion,
    ) -> Self {
        let step = STEP * optics.depth_of_field(framing.pixel_pitch());
        if surface.is_flat() {
            return Self::flat(step);
        }
        let (x0, y0, x1, y1) = footprint(optics, framing, motion);
        let (low, high) = surface.range(x0, y0, x1, y1);
        let count = 1 + ((high - low) / step).ceil() as u32;
        if count > MOST {
            return Self {
                first: low,
                step: (high - low) / f64::from(MOST - 1),
                count: MOST,
            };
        }
        Self {
            first: low,
            step,
            count,
        }
    }

    /// Level `k`'s height, µm.
    pub fn height(&self, k: u32) -> f64 {
        self.first + f64::from(k) * self.step
    }

    /// Level `k`'s weight at a pixel `height` µm high: its hat, 1 at the level and 0 a step
    /// away; the lowest level's held at 1 below it, and the highest's above it.
    pub fn weight(&self, k: u32, height: f32) -> f32 {
        let level = self.height(k) as f32;
        weight(
            height,
            level,
            (1.0 / self.step) as f32,
            k == 0,
            k + 1 == self.count,
        )
    }
}

/// A level's weight at a pixel `height` µm high, the level at `level`, `inv_step` the levels
/// per µm.
pub fn weight(height: f32, level: f32, inv_step: f32, lowest: bool, highest: bool) -> f32 {
    let mut t = (height - level) * inv_step;
    if (t < 0.0 && lowest) || (t > 0.0 && highest) {
        t = 0.0;
    }
    (1.0 - t.abs()).max(0.0)
}

/// The box on the slide the frame sees over its exposure, the stage moving: (x0, y0, x1, y1),
/// µm.
pub fn footprint(optics: &Optics, framing: &Framing, motion: &Motion) -> (f64, f64, f64, f64) {
    let (x0, y0, x1, y1) = framing.bounds(optics);
    let travel = motion.travel(framing.height);
    (
        x0 + travel.0.min(0.0),
        y0 + travel.1.min(0.0),
        x1 + travel.0.max(0.0),
        y1 + travel.1.max(0.0),
    )
}

/// Each frame pixel's height on `surface`, row by row, µm: where its middle looks at the
/// middle of its row's exposure.
pub fn heights(surface: &Surface, optics: &Optics, framing: &Framing, motion: &Motion) -> Vec<f32> {
    let w = framing.width as usize;
    (0..w * framing.height as usize)
        .into_par_iter()
        .map(|k| {
            let (col, row) = ((k % w) as f64, (k / w) as f64);
            let (x, y) = framing.position(optics, col, row);
            let (dx, dy) = motion.offset(row, 0, 1);
            surface.height(x + dx, y + dy) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::PointUm;

    /// A frame of 192 × 128 sensor sites of 2.4 µm, its middle at (5,000, 3,000) µm.
    fn framing() -> Framing {
        Framing::whole(PointUm::new(5_000.0, 3_000.0), (192, 128), 2.4)
    }

    fn tilted(tilt: [f64; 2]) -> Surface {
        Surface {
            tilt,
            pivot: (5_000.0, 3_000.0),
            ..Surface::FLAT
        }
    }

    #[test]
    fn a_flat_specimen_is_one_level_and_a_tilted_one_as_many_as_cover_it() {
        let (f, o) = (framing(), Optics::dry(20.0, 0.4));
        let step = 0.25 * o.depth_of_field(2.4);
        assert_eq!(
            Levels::for_frame(&Surface::FLAT, &o, &f, &Motion::STILL),
            Levels::flat(step)
        );
        // 192 pixels of 0.12 µm across, 23.04 µm, at 20 µm a mm: 0.4608 µm high, under a
        // step of 0.93 µm, so 2 levels from its lowest.
        let l = Levels::for_frame(&tilted([20.0, 0.0]), &o, &f, &Motion::STILL);
        assert_eq!(l.count, 1 + (0.4608 / step).ceil() as u32);
        assert_eq!(l.count, 2);
        assert!((l.first + 0.2304).abs() < 1e-9 && (l.step - step).abs() < 1e-12);
        assert!(l.height(l.count - 1) >= 0.2304);
        // Moving, its footprint grows the way it moves: 10 µm along x, then 5 µm down y and
        // back along x.
        let moving = Motion {
            velocity: (1_000.0, 0.0),
            exposure: 0.01,
            line_time: 0.0,
        };
        let (x0, _, x1, _) = footprint(&o, &f, &moving);
        assert!(
            (x0 - (5_000.0 - 11.52)).abs() < 1e-9 && (x1 - (5_000.0 + 11.52 + 10.0)).abs() < 1e-9
        );
        let l = Levels::for_frame(&tilted([20.0, 0.0]), &o, &f, &moving);
        assert_eq!(l.count, 1 + ((0.4608 + 0.2) / step).ceil() as u32);
        let back = Motion {
            velocity: (-1_000.0, -500.0),
            ..moving
        };
        let (x0, y0, x1, y1) = footprint(&o, &f, &back);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            near(x0, 5_000.0 - 11.52 - 10.0)
                && near(x1, 5_000.0 + 11.52)
                && near(y0, 3_000.0 - 7.68 - 5.0)
                && near(y1, 3_000.0 + 7.68),
            "{:?}",
            (x0, y0, x1, y1)
        );
        let up = Motion {
            velocity: (0.0, 500.0),
            ..moving
        };
        let (_, y0, _, y1) = footprint(&o, &f, &up);
        assert!(near(y0, 3_000.0 - 7.68) && near(y1, 3_000.0 + 7.68 + 5.0));
    }

    #[test]
    fn a_frame_takes_at_most_its_most_levels() {
        // At 50×, 0.48 µm apart: a frame swept 2 mm along a tilt of 20 µm a mm would take
        // 86 levels; it takes 32, as far apart as cover it.
        let o = Optics::dry(50.0, 0.55);
        let fast = Motion {
            velocity: (20_000.0, 0.0),
            exposure: 0.1,
            line_time: 0.0,
        };
        let surface = tilted([20.0, 0.0]);
        let l = Levels::for_frame(&surface, &o, &framing(), &fast);
        assert_eq!(l.count, MOST);
        let (x0, y0, x1, y1) = footprint(&o, &framing(), &fast);
        let (low, high) = surface.range(x0, y0, x1, y1);
        assert!((l.height(MOST - 1) - high).abs() < 1e-9 && l.first == low);
        assert!(l.step > 0.25 * o.depth_of_field(2.4));
    }

    #[test]
    fn each_height_is_weighed_between_the_two_levels_either_side_and_the_weights_sum_to_one() {
        let l = Levels {
            first: -1.0,
            step: 0.5,
            count: 5,
        };
        // At a level, all of it.
        assert_eq!(l.weight(2, 0.0), 1.0);
        assert_eq!(l.weight(1, 0.0), 0.0);
        assert_eq!(l.weight(3, 0.0), 0.0);
        // A quarter of the way from level 2 to 3.
        assert!((l.weight(2, 0.125) - 0.75).abs() < 1e-6);
        assert!((l.weight(3, 0.125) - 0.25).abs() < 1e-6);
        for i in 0..=400 {
            let h = -1.2 + 2.4 * i as f32 / 400.0;
            let sum: f32 = (0..l.count).map(|k| l.weight(k, h)).sum();
            assert!((sum - 1.0).abs() < 1e-6, "at {h}: {sum}");
            assert!((0..l.count).filter(|k| l.weight(*k, h) > 0.0).count() <= 2);
        }
        // Below the lowest and above the highest, held.
        assert_eq!(l.weight(0, -1.1), 1.0);
        assert_eq!(l.weight(4, 1.1), 1.0);
        assert_eq!(l.weight(1, -1.1), 0.0);
    }

    #[test]
    fn each_pixel_has_the_height_under_its_middle() {
        let (f, o) = (framing(), Optics::dry(20.0, 0.4));
        let s = tilted([10.0, -5.0]);
        let h = heights(&s, &o, &f, &Motion::STILL);
        assert_eq!(h.len(), 192 * 128);
        for (col, row) in [(0, 0), (191, 0), (95, 63), (17, 127)] {
            let (x, y) = f.position(&o, f64::from(col), f64::from(row));
            let expected = s.height(x, y) as f32;
            assert_eq!(h[row as usize * 192 + col as usize], expected);
        }
        // Moving, at the middle of its row's exposure.
        let moving = Motion {
            velocity: (1_000.0, 400.0),
            exposure: 0.01,
            line_time: 0.001,
        };
        let h = heights(&s, &o, &f, &moving);
        let (x, y) = f.position(&o, 5.0, 10.0);
        let t = 10.0 * 0.001 + 0.005;
        let expected = s.height(x + 1_000.0 * t, y + 400.0 * t) as f32;
        assert!((h[10 * 192 + 5] - expected).abs() < 1e-6);
    }
}
