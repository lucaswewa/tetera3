//! Sharpness (P3.01, ADR-0040): how sharp an image is, by four measures, each greatest in
//! focus. Autofocus and the smart z-stacks (P3.03) are built on it.
//!
//! **What it reads:** the image's green, binned to [`GREEN_WIDTH`] values across at the most:
//! a Bayer mosaic's greens, each 2 × 2 tile's two averaged; an RGB image's green channel; a
//! grey image as it is. The binning is by the least whole number that brings it within the
//! width, each value a block's mean, the part blocks at the right and the bottom left out
//! ([`green`]). Binned so, a measure takes a few milliseconds a frame, whatever the camera.
//!
//! **The measures** ([`Measure`]), on that grey image `G`:
//! - **Brenner's gradient:** the mean, over the image, of `(G[x + 2, y] − G[x, y])²`;
//! - **the Laplacian's variance:** the variance, over the interior, of the 4-neighbour
//!   Laplacian;
//! - **the normalised variance,** the default: `Σ (G − μ)² / (N μ)`, 0 where the mean μ isn't
//!   above 0 (Groen, Young and Ligthart, 1985; Sun, Duthaler and Nelson, 2004);
//! - **Tenengrad:** the mean, over the interior, of `Gx² + Gy²`, the Sobel operator's
//!   gradients.
//!
//! Each is a number that is greatest in focus, in the image's own counts. So it is comparable
//! from frame to frame of one camera's setup, its format, size, binning, exposure and gain,
//! and not across setups: a measure from 8-bit frames isn't one from 12-bit frames.
//!
//! Ported from Tetera's `focus.rs` (P1.16a), on the crate's images and every format the
//! cameras give.
//!
//! ```
//! use tetera_imaging::Image;
//! use tetera_imaging::focus::{Measure, sharpness_of_image};
//!
//! # fn main() -> tetera_core::Result<()> {
//! // A checkerboard of 4-pixel squares, and the same smoothed.
//! let sharp = Image::from_fn(64, 64, 1, |x, y, _| if (x / 4 + y / 4) % 2 == 0 { 900u16 } else { 300 })?;
//! let soft = Image::from_fn(64, 64, 1, |x, y, _| {
//!     let wave = |v: u32| (std::f64::consts::PI * (f64::from(v) + 0.5) / 4.0).sin();
//!     (600.0 + 300.0 * wave(x) * wave(y)) as u16
//! })?;
//! for measure in Measure::ALL {
//!     let (s, f) = (sharpness_of_image(sharp.view(), measure)?, sharpness_of_image(soft.view(), measure)?);
//!     assert!(s > f, "{measure:?}: {s} against {f}");
//! }
//! # Ok(())
//! # }
//! ```

use crate::image::{Image, ImageRef, Integer, Sample};
use crate::mosaic::MosaicRef;
use crate::register::plane::{Colour, Source};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use tetera_core::frame::PixelView;
use tetera_core::{Error, Result};

/// The most values across that the measures read: the green is binned by the least whole
/// number that brings it within this.
pub const GREEN_WIDTH: u32 = 512;

/// A sharpness measure: each greater the sharper the image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Brenner's gradient: the mean square of the difference two values apart, across.
    Brenner,
    /// The variance of the 4-neighbour Laplacian.
    LaplacianVariance,
    /// The normalised variance: the variance over the mean. The default.
    #[default]
    NormalisedVariance,
    /// Tenengrad: the mean square of the Sobel gradient's magnitude.
    Tenengrad,
}

impl Measure {
    /// Every measure.
    pub const ALL: [Self; 4] = [
        Self::Brenner,
        Self::LaplacianVariance,
        Self::NormalisedVariance,
        Self::Tenengrad,
    ];

    /// Its name, as JSON writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Brenner => "brenner",
            Self::LaplacianVariance => "laplacian_variance",
            Self::NormalisedVariance => "normalised_variance",
            Self::Tenengrad => "tenengrad",
        }
    }

    /// Its value on `image`, a grey image of at least 3 × 3, so that every measure has an
    /// interior.
    pub fn of(self, image: ImageRef<'_, f32>) -> Result<f64> {
        let (w, h) = (image.width(), image.height());
        if image.channels() != 1 || w < 3 || h < 3 {
            return Err(Error::invalid_argument(format!(
                "a sharpness measure takes a grey image of 3 × 3 at least, not {w} × {h} of {} \
                 channels",
                image.channels()
            )));
        }
        Ok(match self {
            Self::Brenner => brenner(image),
            Self::LaplacianVariance => laplacian_variance(image),
            Self::NormalisedVariance => normalised_variance(image),
            Self::Tenengrad => tenengrad(image),
        })
    }
}

/// `measure` of `frame`'s green, binned to [`GREEN_WIDTH`] across: a Bayer mosaic's greens,
/// an RGB or RGBA frame's green, or a grey frame's values, in bytes, 16-bit words or planes of
/// floats.
pub fn sharpness<F: PixelView + Sync>(frame: &F, measure: Measure) -> Result<f64> {
    measure.of(green(frame, GREEN_WIDTH)?.view())
}

/// `measure` of `mosaic`'s greens, binned to [`GREEN_WIDTH`] across.
pub fn sharpness_of_mosaic<S: Integer>(mosaic: MosaicRef<'_, S>, measure: Measure) -> Result<f64> {
    measure.of(green_of_mosaic(mosaic, GREEN_WIDTH)?.view())
}

/// `measure` of `image`'s green, binned to [`GREEN_WIDTH`] across: an RGB or RGBA image's
/// green channel, or a grey image's values.
pub fn sharpness_of_image<T: Sample>(image: ImageRef<'_, T>, measure: Measure) -> Result<f64> {
    measure.of(green_of_image(image, GREEN_WIDTH)?.view())
}

/// `frame`'s green, binned by the least whole number that leaves at most `max_width` values
/// across, each the mean of its block, the part blocks at the right and the bottom left out:
/// at least 3 × 3. A Bayer mosaic's green is each whole 2 × 2 tile's two greens averaged, so
/// it is a tile to a value before binning.
pub fn green<F: PixelView + Sync>(frame: &F, max_width: u32) -> Result<Image<f32>> {
    binned(&Source::of_frame(frame)?, max_width)
}

/// `mosaic`'s greens, as [`green`] gives a Bayer frame's.
pub fn green_of_mosaic<S: Integer>(mosaic: MosaicRef<'_, S>, max_width: u32) -> Result<Image<f32>> {
    binned(&Source::of_mosaic(mosaic), max_width)
}

/// `image`'s green, as [`green`] gives a frame's: an RGB or RGBA image's green channel, or a
/// grey image's values.
pub fn green_of_image<T: Sample>(image: ImageRef<'_, T>, max_width: u32) -> Result<Image<f32>> {
    binned(&Source::of_image(image)?, max_width)
}

/// `source`'s green, binned to at most `max_width` across.
fn binned(source: &Source<'_>, max_width: u32) -> Result<Image<f32>> {
    if max_width < 3 {
        return Err(Error::invalid_argument(format!(
            "the green binned to {max_width} across: 3 at least"
        )));
    }
    let (width, _) = source.plane_size();
    let bin = width.div_ceil(max_width).max(1);
    let green = source.plane(Colour::Green, bin)?;
    if green.width() < 3 || green.height() < 3 {
        return Err(Error::invalid_argument(format!(
            "{}'s green, binned by {bin}, is {} × {}: a sharpness measure takes 3 × 3 at least",
            source.describe(),
            green.width(),
            green.height()
        )));
    }
    Ok(green)
}

/// `f` of each row of `rows`, on the rayon pool, added in order, so that a measure is the same
/// on every run.
fn by_rows<T: Send>(rows: Range<u32>, f: impl Fn(u32) -> T + Sync + Send) -> Vec<T> {
    rows.into_par_iter().map(f).collect()
}

/// The value at `x` of `row`, as a float.
fn at(row: &[f32], x: usize) -> f64 {
    f64::from(row[x])
}

/// Brenner's gradient: the mean over the image of `(G[x + 2, y] − G[x, y])²`.
fn brenner(g: ImageRef<'_, f32>) -> f64 {
    let (w, h) = (g.width() as usize, g.height());
    let sum: f64 = by_rows(0..h, |y| {
        let row = g.row(y);
        (0..w - 2)
            .map(|x| {
                let d = at(row, x + 2) - at(row, x);
                d * d
            })
            .sum::<f64>()
    })
    .iter()
    .sum();
    sum / (h as usize * (w - 2)) as f64
}

/// The variance, over the interior, of the 4-neighbour Laplacian.
fn laplacian_variance(g: ImageRef<'_, f32>) -> f64 {
    let (w, h) = (g.width() as usize, g.height());
    let (sum, squares) = by_rows(1..h - 1, |y| {
        let (above, row, below) = (g.row(y - 1), g.row(y), g.row(y + 1));
        let (mut sum, mut squares) = (0.0, 0.0);
        for x in 1..w - 1 {
            let l =
                at(row, x - 1) + at(row, x + 1) + at(above, x) + at(below, x) - 4.0 * at(row, x);
            sum += l;
            squares += l * l;
        }
        (sum, squares)
    })
    .iter()
    .fold((0.0, 0.0), |(s, q), (rs, rq)| (s + rs, q + rq));
    let n = ((h as usize - 2) * (w - 2)) as f64;
    let mean = sum / n;
    (squares / n - mean * mean).max(0.0)
}

/// The normalised variance: `Σ (G − μ)² / (N μ)`, 0 when the mean μ is 0 or below.
fn normalised_variance(g: ImageRef<'_, f32>) -> f64 {
    let (w, h) = (g.width() as usize, g.height());
    let n = (w * h as usize) as f64;
    let total: f64 = by_rows(0..h, |y| {
        g.row(y).iter().map(|&v| f64::from(v)).sum::<f64>()
    })
    .iter()
    .sum();
    let mean = total / n;
    if mean <= 0.0 {
        return 0.0;
    }
    let squares: f64 = by_rows(0..h, |y| {
        g.row(y)
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
    })
    .iter()
    .sum();
    squares / (n * mean)
}

/// Tenengrad: the mean, over the interior, of `Gx² + Gy²`, the Sobel operator's gradients.
fn tenengrad(g: ImageRef<'_, f32>) -> f64 {
    let (w, h) = (g.width() as usize, g.height());
    let sum: f64 = by_rows(1..h - 1, |y| {
        let (above, row, below) = (g.row(y - 1), g.row(y), g.row(y + 1));
        (1..w - 1)
            .map(|x| {
                let gx = at(above, x + 1) + 2.0 * at(row, x + 1) + at(below, x + 1)
                    - at(above, x - 1)
                    - 2.0 * at(row, x - 1)
                    - at(below, x - 1);
                let gy = at(below, x - 1) + 2.0 * at(below, x) + at(below, x + 1)
                    - at(above, x - 1)
                    - 2.0 * at(above, x)
                    - at(above, x + 1);
                gx * gx + gy * gy
            })
            .sum::<f64>()
    })
    .iter()
    .sum();
    sum / ((h as usize - 2) * (w - 2)) as f64
}

#[cfg(test)]
mod tests;
