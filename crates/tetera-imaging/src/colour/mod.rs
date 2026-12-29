//! Colour (P3.07, ADR-0046): a white balance's gains on a mosaic's sites or an RGB image's
//! samples, and a colour matrix on an RGB image's pixels. They are the CPU's reference of
//! the ISP's `white_balance` and `colour_matrix` steps, whose kernels are `tetera-compute`'s
//! `kernels::isp`; [`colorimetry`] and [`fit`] are what the workflows that measure them
//! judge and fit with. Ported from Tetera's `colour.rs`, `colorimetry.rs` and `fit.rs`.
//!
//! - **The white balance** gains each colour by its own factor: a mosaic's sites by the
//!   colour of their filter, its two greens alike, and an RGB image's samples by their
//!   channel. Its gains are the flat field's fixed point, 1/4096ths
//!   ([`GAIN_ONE`](crate::correct::GAIN_ONE)), applied as it applies them:
//!   `min((v · g + 2048) >> 12, max)`, in 32 bits.
//! - **The colour matrix** makes each pixel's red, green and blue of all three of its own:
//!   a 3 × 3 matrix in 1/16384ths ([`MATRIX_ONE`]), each entry within ±[`MATRIX_LIMIT`],
//!   summed in 64 bits and rounded once, halves up, then clamped to `0..=max`:
//!   `clamp((Σ m · v + 8192) >> 14, 0, max)`.
//! - **They are two steps,** where Tetera's were one matrix of the matrix times the gains:
//!   the white balance goes on the mosaic, before demosaicing, so that the demosaicing sees
//!   its colours level, and the matrix after it (ADR-0046).
//!
//! ```
//! use tetera_imaging::Image;
//! use tetera_imaging::colour::{Colours, balance, colour_matrix, fixed_gains, fixed_matrix};
//!
//! # fn main() -> tetera_core::Result<()> {
//! // A grey under a warm light: its red bright and its blue dim, then balanced.
//! let warm = Image::new(1, 1, 3, vec![1_200u16, 1_000, 500])?;
//! let gains = fixed_gains([1.0, 1.2, 2.4])?;
//! let level = balance(warm.view(), Colours::Rgb, gains, 4_095)?;
//! assert_eq!(level.samples(), [1_200, 1_200, 1_200]);
//!
//! // A matrix whose rows each sum to 1 keeps a grey grey, and takes out a crosstalk.
//! let matrix = fixed_matrix(&[[1.5, -0.25, -0.25], [-0.25, 1.5, -0.25], [-0.25, -0.25, 1.5]])?;
//! let grey = colour_matrix(level.view(), &matrix, 4_095)?;
//! assert_eq!(grey.samples(), [1_200, 1_200, 1_200]);
//! let mixed = Image::new(1, 1, 3, vec![1_000u16, 200, 200])?;
//! let pure = colour_matrix(mixed.view(), &matrix, 4_095)?;
//! assert_eq!(pure.samples(), [1_400, 0, 0]);
//! # Ok(())
//! # }
//! ```

pub mod colorimetry;
pub mod fit;

use crate::correct::{GAIN_BITS, GAIN_ONE};
use crate::image::channels_text;
use crate::{Image, ImageMut, ImageRef, Integer};
use rayon::iter::ParallelIterator;
use tetera_core::frame::{BayerPattern, Channel};
use tetera_core::{Error, Result};

#[cfg(test)]
mod tests;

/// The colours' names, red, green and blue, as the gains and the matrix's rows are ordered.
pub const NAMES: [&str; 3] = ["red", "green", "blue"];

/// A gain the white balance holds: below 16, as a gain of the flat field's fixed point is.
pub const MOST_GAIN: f64 = 65_535.0 / GAIN_ONE as f64;

/// 1 in the colour matrix's fixed point: 1/16384ths.
pub const MATRIX_ONE: i32 = 16_384;

/// The colour matrix's fixed point's bits: an entry is `m / 2^14`.
pub const MATRIX_BITS: u32 = 14;

/// The largest an entry of the colour matrix may be, either way: within it, an entry in
/// 1/16384ths fits 21 bits, and its products with 16-bit samples, summed, 64.
pub const MATRIX_LIMIT: f64 = 64.0;

/// Which colour each of a frame's samples is, for its white balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colours {
    /// A Bayer mosaic's sites, one channel, by its pattern from its first site: its two
    /// greens alike.
    Mosaic(BayerPattern),
    /// An RGB image's samples, by their channel.
    Rgb,
}

impl Colours {
    /// The channels a frame of these colours has: 1 for a mosaic, 3 for RGB.
    pub fn channels(self) -> u8 {
        match self {
            Colours::Mosaic(_) => 1,
            Colours::Rgb => 3,
        }
    }

    /// Where a mosaic's red site is in its 2 × 2 tile, across and down: the blue site is
    /// across from it each way, and the greens on the other two. None for RGB.
    pub fn red_site(self) -> Option<(u32, u32)> {
        let Colours::Mosaic(pattern) = self else {
            return None;
        };
        let tile = [(0, 0), (1, 0), (0, 1), (1, 1)];
        tile.into_iter()
            .find(|&(x, y)| pattern.channel_at(x, y) == Channel::Red)
    }

    /// The colour of sample `s` of row `y`, 0 red, 1 green, 2 blue: as the kernel finds it,
    /// from the red site's place in the tile, or the sample's channel.
    pub fn at(self, s: u32, y: u32) -> usize {
        match self.red_site() {
            None => (s % 3) as usize,
            Some((rx, ry)) => {
                let (across, down) = ((s & 1) == rx, (y & 1) == ry);
                match (across, down) {
                    (true, true) => 0,
                    (false, false) => 2,
                    _ => 1,
                }
            }
        }
    }
}

/// `gains`, red's, green's and blue's, as factors, in the flat field's fixed point,
/// 1/4096ths, rounded: each above 0 and below [`MOST_GAIN`], or refused, naming the colour.
pub fn fixed_gains(gains: [f64; 3]) -> Result<[u16; 3]> {
    let mut out = [0u16; 3];
    for (c, g) in gains.iter().enumerate() {
        let fixed = (g * f64::from(GAIN_ONE)).round();
        if !(g.is_finite() && fixed >= 1.0 && fixed <= f64::from(u16::MAX)) {
            return Err(Error::invalid_argument(format!(
                "a white balance gains each colour more than 0 times and less than {MOST_GAIN:.2}, \
                 not {g} for {}",
                NAMES[c]
            )));
        }
        out[c] = fixed as u16;
    }
    Ok(out)
}

/// Checks `frame` has the channels `colours` says.
fn coloured<T: Integer>(frame: &ImageRef<'_, T>, colours: Colours) -> Result<()> {
    if frame.channels() != colours.channels() {
        return Err(Error::invalid_argument(format!(
            "a white balance of {} takes {}, not {}",
            match colours {
                Colours::Mosaic(_) => "a mosaic",
                Colours::Rgb => "RGB",
            },
            channels_text(colours.channels()),
            channels_text(frame.channels())
        )));
    }
    Ok(())
}

/// `frame`, of `colours`, each sample times its colour's gain of `gains`, in 1/4096ths,
/// rounded halves up and clamped to `max`: a new image, packed.
pub fn balance<T: Integer>(
    frame: ImageRef<'_, T>,
    colours: Colours,
    gains: [u16; 3],
    max: u32,
) -> Result<Image<T>> {
    let mut out = Image::zeroed(frame.width(), frame.height(), frame.channels())?;
    balance_into(frame, colours, gains, max, out.view_mut())?;
    Ok(out)
}

/// `frame`, of `colours`, each sample times its colour's gain of `gains`, in 1/4096ths,
/// rounded halves up and clamped to `max`, its full scale, into `out`, of `frame`'s size and
/// channels: `min((v · g + 2048) >> 12, max)`, in 32 bits, as the flat field's gains.
pub fn balance_into<T: Integer>(
    frame: ImageRef<'_, T>,
    colours: Colours,
    gains: [u16; 3],
    max: u32,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    coloured(&frame, colours)?;
    out.expect(
        "the white balance",
        frame.width(),
        frame.height(),
        frame.channels(),
    )?;
    let half = 1u32 << (GAIN_BITS - 1);
    out.par_rows().for_each(|(y, row)| {
        for (s, (o, &v)) in row.iter_mut().zip(frame.row(y)).enumerate() {
            let g = u32::from(gains[colours.at(s as u32, y)]);
            let v: u32 = v.into();
            *o = T::saturating_from(((v * g + half) >> GAIN_BITS).min(max));
        }
    });
    Ok(())
}

/// `matrix`, row by row, in 1/16384ths, rounded: each entry finite and within
/// ±[`MATRIX_LIMIT`], or refused, naming it.
pub fn fixed_matrix(matrix: &[[f64; 3]; 3]) -> Result<[i32; 9]> {
    let mut out = [0i32; 9];
    for (r, row) in matrix.iter().enumerate() {
        for (c, &m) in row.iter().enumerate() {
            if !(m.is_finite() && m.abs() <= MATRIX_LIMIT) {
                return Err(Error::invalid_argument(format!(
                    "a colour matrix's entries are finite and within ±{MATRIX_LIMIT}, not {m} \
                     ({}'s of {})",
                    NAMES[r], NAMES[c]
                )));
            }
            out[r * 3 + c] = (m * f64::from(MATRIX_ONE)).round() as i32;
        }
    }
    Ok(out)
}

/// `frame`, RGB, each pixel through `matrix`, in 1/16384ths, rounded halves up and clamped
/// to `0..=max`: a new image, packed.
pub fn colour_matrix<T: Integer>(
    frame: ImageRef<'_, T>,
    matrix: &[i32; 9],
    max: u32,
) -> Result<Image<T>> {
    let mut out = Image::zeroed(frame.width(), frame.height(), frame.channels())?;
    colour_matrix_into(frame, matrix, max, out.view_mut())?;
    Ok(out)
}

/// `frame`, RGB, each pixel through `matrix`, in 1/16384ths, row by row, into `out`, of
/// `frame`'s size: each colour `clamp((Σ m · v + 8192) >> 14, 0, max)`, its sum in 64 bits.
pub fn colour_matrix_into<T: Integer>(
    frame: ImageRef<'_, T>,
    matrix: &[i32; 9],
    max: u32,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    if frame.channels() != 3 {
        return Err(Error::invalid_argument(format!(
            "a colour matrix takes RGB, not {}",
            channels_text(frame.channels())
        )));
    }
    out.expect("the colour matrix", frame.width(), frame.height(), 3)?;
    let half = 1i64 << (MATRIX_BITS - 1);
    let most = i64::from(max);
    out.par_rows().for_each(|(y, row)| {
        let pixels = (row.as_chunks_mut::<3>().0.iter_mut()).zip(frame.row(y).as_chunks::<3>().0);
        for (o, p) in pixels {
            let rgb: [i64; 3] = p.map(|v| i64::from(Into::<u32>::into(v)));
            for (c, v) in o.iter_mut().enumerate() {
                let m = &matrix[c * 3..c * 3 + 3];
                let sum: i64 = (0..3).map(|k| i64::from(m[k]) * rgb[k]).sum();
                *v = T::saturating_from(((sum + half) >> MATRIX_BITS).clamp(0, most) as u32);
            }
        }
    });
    Ok(())
}
