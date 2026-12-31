//! Synthetic tiles, to try the stitching on (Tetera's, its P3.02c): a slide that can be drawn
//! at any point, and a scan of it with the stage's errors and the camera's noise, its tiles in
//! 8-bit RGB as developed tiles are.
//!
//! The slide is bright glass, and inside an ellipse in its middle, tissue: many soft dark
//! spots, small deep ones like nuclei and larger faint ones like cells. Each tile is drawn
//! from the slide at its true place, which isn't a whole number of pixels, so its shift is
//! known exactly.

use crate::placement::{Frame, Pair};
use std::f64::consts::PI;
use tetera_ext_api::core::PointPx;
use tetera_imaging::Image;

/// How bright glass is, from 0 to 1.
pub const GLASS: f32 = 0.9;
/// How many pixels of tissue there are for each nucleus, and for each cell.
const NUCLEUS_EVERY: f64 = 250.0;
const CELL_EVERY: f64 = 1_500.0;
/// The side of the squares the slide's spots are filed under, pixels.
const SQUARE: f64 = 32.0;
/// How far a spot reaches, in its widths (σ): past it, it is less than 0.0004 of its depth.
const REACH: f64 = 4.0;

/// Random numbers from a seed, always the same for one seed: SplitMix64 (Steele, Lea and
/// Flood, 2014).
#[derive(Debug, Clone)]
pub struct Random(u64);

impl Random {
    /// The numbers that `seed` gives.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next number, from 0 to 2⁶⁴ − 1.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 up to 1, each as likely.
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A number from `low` up to `high`, each as likely.
    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.uniform()
    }

    /// A number from the normal distribution of mean 0 and width 1 (Box and Muller, 1958).
    pub fn normal(&mut self) -> f64 {
        let u = 1.0 - self.uniform();
        let v = self.uniform();
        (-2.0 * u.ln()).sqrt() * (2.0 * PI * v).cos()
    }
}

/// A soft dark spot: `depth` darker at its middle, fading as a Gaussian of width `width`.
#[derive(Debug, Clone, Copy)]
struct Spot {
    at: [f64; 2],
    width: f64,
    depth: f64,
}

/// A slide that can be drawn at any point.
#[derive(Debug, Clone)]
pub struct Scene {
    size: [f64; 2],
    /// The tissue's ellipse: its middle and its half-axes.
    middle: [f64; 2],
    half: [f64; 2],
    spots: Vec<Spot>,
    /// The spots that reach each square, row by row.
    columns: usize,
    squares: Vec<Vec<u32>>,
}

impl Scene {
    /// A slide `size` pixels across and down. Tissue fills an ellipse in its middle, `tissue`
    /// of the slide's width and height.
    pub fn new(size: [f64; 2], tissue: f64, random: &mut Random) -> Self {
        let middle = size.map(|s| s / 2.0);
        let half = size.map(|s| s * tissue / 2.0);
        let area = PI * half[0] * half[1];
        let mut spots = Vec::new();
        for (every, widths, depths) in [
            (NUCLEUS_EVERY, (2.0, 4.0), (0.25, 0.45)),
            (CELL_EVERY, (6.0, 14.0), (0.05, 0.15)),
        ] {
            let count = (area / every).round() as usize;
            let mut made = 0;
            while made < count {
                let at = [random.between(-1.0, 1.0), random.between(-1.0, 1.0)];
                if at[0] * at[0] + at[1] * at[1] > 1.0 {
                    continue;
                }
                spots.push(Spot {
                    at: [middle[0] + at[0] * half[0], middle[1] + at[1] * half[1]],
                    width: random.between(widths.0, widths.1),
                    depth: random.between(depths.0, depths.1),
                });
                made += 1;
            }
        }
        let columns = (size[0] / SQUARE).ceil().max(1.0) as usize;
        let rows = (size[1] / SQUARE).ceil().max(1.0) as usize;
        let mut squares = vec![Vec::new(); columns * rows];
        for (k, spot) in spots.iter().enumerate() {
            let reach = REACH * spot.width;
            let square = |v: f64, n: usize| ((v / SQUARE).floor().max(0.0) as usize).min(n - 1);
            for y in square(spot.at[1] - reach, rows)..=square(spot.at[1] + reach, rows) {
                for x in square(spot.at[0] - reach, columns)..=square(spot.at[0] + reach, columns) {
                    squares[y * columns + x].push(k as u32);
                }
            }
        }
        Self {
            size,
            middle,
            half,
            spots,
            columns,
            squares,
        }
    }

    /// How many pixels across and down it is.
    pub fn size(&self) -> [f64; 2] {
        self.size
    }

    /// How bright the slide is at `x` across and `y` down, from 0 to 1. Glass outside it.
    pub fn at(&self, x: f64, y: f64) -> f32 {
        if !(0.0..self.size[0]).contains(&x) || !(0.0..self.size[1]).contains(&y) {
            return GLASS;
        }
        let square = (y / SQUARE) as usize * self.columns + (x / SQUARE) as usize;
        let mut value = f64::from(GLASS);
        for &k in &self.squares[square] {
            let spot = &self.spots[k as usize];
            let (dx, dy) = (x - spot.at[0], y - spot.at[1]);
            let far = (dx * dx + dy * dy) / (spot.width * spot.width);
            if far < REACH * REACH {
                value -= spot.depth * (-far / 2.0).exp();
            }
        }
        value.max(0.05) as f32
    }

    /// A tile of `size` pixels whose top-left pixel lies at `at`, with noise of width `noise`
    /// added to each pixel: in 8-bit RGB, each colour alike, 1 at 255.
    pub fn tile(
        &self,
        at: [f64; 2],
        size: (u32, u32),
        noise: f64,
        random: &mut Random,
    ) -> Image<u8> {
        let (w, h) = size;
        let mut samples = Vec::with_capacity(w as usize * h as usize * 3);
        for y in 0..h {
            for x in 0..w {
                let clean = f64::from(self.at(at[0] + f64::from(x), at[1] + f64::from(y)));
                let v = ((clean + noise * random.normal()) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                samples.extend([v, v, v]);
            }
        }
        Image::new(w, h, 3, samples).expect("a tile has a value for each pixel")
    }

    /// How much of the piece of slide of `size` pixels at `at` is tissue, from 0 to 1: the
    /// share of points, every 4 pixels, that lie in the tissue's ellipse.
    pub fn tissue_in(&self, at: [f64; 2], size: [f64; 2]) -> f64 {
        let along =
            |k: usize| (0..(size[k] / 4.0).ceil() as usize).map(move |i| at[k] + 4.0 * i as f64);
        let (mut inside, mut all) = (0, 0);
        for y in along(1) {
            for x in along(0) {
                let (u, v) = (
                    (x - self.middle[0]) / self.half[0],
                    (y - self.middle[1]) / self.half[1],
                );
                inside += usize::from(u * u + v * v <= 1.0);
                all += 1;
            }
        }
        if all == 0 {
            0.0
        } else {
            inside as f64 / all as f64
        }
    }
}

/// A scan to make: tiles on a grid, each taken with a random error of the stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// How many tiles across.
    pub columns: usize,
    /// How many tiles down.
    pub rows: usize,
    /// Each tile's width and height, pixels.
    pub size: (u32, u32),
    /// How much neighbours overlap, a share of a tile's side: 0.1 is 10 %.
    pub overlap: f64,
    /// The width (σ) of the stage's error along each axis, pixels.
    pub stage_error: f64,
    /// The width (σ) of each pixel's noise, glass being 0.9.
    pub noise: f64,
    /// How much of the slide's width and height the tissue's ellipse fills.
    pub tissue: f64,
    /// The seed of the slide, the errors and the noise.
    pub seed: u64,
}

impl Default for Grid {
    /// 5 × 5 tiles of 1,600 × 1,200, overlapping by 10 %, with stage errors of 10 pixels:
    /// Tetera's.
    fn default() -> Self {
        Self {
            columns: 5,
            rows: 5,
            size: (1_600, 1_200),
            overlap: 0.1,
            stage_error: 10.0,
            noise: 0.02,
            tissue: 0.7,
            seed: 1,
        }
    }
}

/// A synthetic scan: the slide, its tiles row by row, where the stage says each lies, and
/// where each truly lies.
#[derive(Debug, Clone)]
pub struct Synthetic {
    /// The slide the tiles were taken of.
    pub scene: Scene,
    /// The tiles, row by row.
    pub tiles: Vec<Image<u8>>,
    /// Where the stage says each lies, and its size.
    pub frames: Vec<Frame>,
    /// Where each tile's top-left pixel truly lies.
    pub truth: Vec<PointPx>,
}

impl Synthetic {
    /// How far `pair`'s second tile truly lies from its first, pixels.
    pub fn true_shift(&self, pair: Pair) -> [f64; 2] {
        let (a, b) = (self.truth[pair.first], self.truth[pair.second]);
        [b.x - a.x, b.y - a.y]
    }

    /// How much of where `pair`'s two tiles truly overlap is tissue, from 0 to 1.
    pub fn tissue_between(&self, pair: Pair) -> f64 {
        let (a, b) = (self.truth[pair.first], self.truth[pair.second]);
        let size = |k: usize| {
            let (w, h) = self.frames[k].size;
            [f64::from(w), f64::from(h)]
        };
        let (sa, sb) = (size(pair.first), size(pair.second));
        let (a, b) = ([a.x, a.y], [b.x, b.y]);
        let from = [a[0].max(b[0]), a[1].max(b[1])];
        let to = [0, 1].map(|k| (a[k] + sa[k]).min(b[k] + sb[k]));
        self.scene
            .tissue_in(from, [0, 1].map(|k| (to[k] - from[k]).max(0.0)))
    }

    /// Each tile's most tissue where it truly overlaps another, over `pairs`: 0 for a tile
    /// over glass, or with no pair.
    pub fn tissue_by_tile(&self, pairs: impl IntoIterator<Item = Pair>) -> Vec<f64> {
        let mut most = vec![0.0f64; self.tiles.len()];
        for pair in pairs {
            let tissue = self.tissue_between(pair);
            for k in [pair.first, pair.second] {
                most[k] = most[k].max(tissue);
            }
        }
        most
    }
}

impl Grid {
    /// How far apart the stage puts neighbours: across, and down.
    pub fn step(&self) -> [f64; 2] {
        [self.size.0, self.size.1].map(|s| (f64::from(s) * (1.0 - self.overlap)).round())
    }

    /// The scan: the slide, then each tile, taken where the stage puts it plus its error.
    pub fn scan(&self) -> Synthetic {
        let mut random = Random::new(self.seed);
        let step = self.step();
        let margin = (6.0 * self.stage_error).ceil() + 8.0;
        let sides = [self.size.0, self.size.1];
        let size = [0, 1].map(|k| {
            let n = [self.columns, self.rows][k].max(1) - 1;
            n as f64 * step[k] + f64::from(sides[k]) + 2.0 * margin
        });
        let scene = Scene::new(size, self.tissue, &mut random);
        let (mut tiles, mut frames, mut truth) = (Vec::new(), Vec::new(), Vec::new());
        for row in 0..self.rows {
            for column in 0..self.columns {
                let expected = [
                    margin + column as f64 * step[0],
                    margin + row as f64 * step[1],
                ];
                let at = expected.map(|e| e + self.stage_error * random.normal());
                tiles.push(scene.tile(at, self.size, self.noise, &mut random));
                frames.push(Frame {
                    expected: PointPx::new(expected[0], expected[1]),
                    size: self.size,
                });
                truth.push(PointPx::new(at[0], at[1]));
            }
        }
        Synthetic {
            scene,
            tiles,
            frames,
            truth,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tetera's tests of its synthetic slide.
    use super::*;

    #[test]
    fn a_scan_is_the_same_for_one_seed() {
        let grid = Grid {
            columns: 2,
            rows: 2,
            size: (64, 48),
            ..Grid::default()
        };
        let (one, again) = (grid.scan(), grid.scan());
        assert_eq!(one.tiles, again.tiles);
        assert_eq!(one.truth, again.truth);
        let other = Grid { seed: 2, ..grid }.scan();
        assert_ne!(one.truth, other.truth);
        // Where the stage says, a step apart; where they truly are, near it.
        assert_eq!(grid.step(), [58.0, 43.0]);
        let step = one.frames[1].expected.x - one.frames[0].expected.x;
        assert_eq!(step, 58.0);
        for (frame, truth) in one.frames.iter().zip(&one.truth) {
            let off = (frame.expected.x - truth.x)
                .abs()
                .max((frame.expected.y - truth.y).abs());
            assert!(off < 6.0 * grid.stage_error);
        }
    }

    #[test]
    fn the_slide_is_glass_with_tissue_in_its_middle() {
        let scene = Scene::new([400.0, 300.0], 0.5, &mut Random::new(1));
        assert_eq!(scene.size(), [400.0, 300.0]);
        // Outside the slide, and far from the tissue: glass.
        assert_eq!(scene.at(-5.0, 10.0), GLASS);
        assert_eq!(scene.at(2.0, 2.0), GLASS);
        // In the tissue, darker.
        let mean = (0..400)
            .map(|k| scene.at(150.0 + (k % 20) as f64 * 5.0, 120.0 + (k / 20) as f64 * 3.0))
            .sum::<f32>()
            / 400.0;
        assert!(mean < GLASS - 0.05, "{mean}");
        assert_eq!(scene.tissue_in([180.0, 130.0], [40.0, 40.0]), 1.0);
        assert_eq!(scene.tissue_in([0.0, 0.0], [40.0, 40.0]), 0.0);
        let half = scene.tissue_in([200.0, 0.0], [200.0, 300.0]);
        assert!((half - 0.196).abs() < 0.02, "{half}");
        // A tile is 8-bit RGB, each colour alike, glass at 0.9 of 255.
        let tile = scene.tile([-50.0, -50.0], (4, 3), 0.0, &mut Random::new(1));
        assert_eq!((tile.width(), tile.height(), tile.channels()), (4, 3, 3));
        assert!(
            tile.samples().iter().all(|&v| v == 229),
            "{:?}",
            tile.samples()
        );
    }

    #[test]
    fn random_numbers_are_spread_as_they_should_be() {
        let mut random = Random::new(5);
        let n = 20_000;
        let uniform: Vec<f64> = (0..n).map(|_| random.uniform()).collect();
        assert!(uniform.iter().all(|u| (0.0..1.0).contains(u)));
        let mean = uniform.iter().sum::<f64>() / n as f64;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
        let normal: Vec<f64> = (0..n).map(|_| random.normal()).collect();
        let mean = normal.iter().sum::<f64>() / n as f64;
        let var = normal.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
        assert!(
            mean.abs() < 0.03 && (var - 1.0).abs() < 0.05,
            "{mean} {var}"
        );
    }
}
