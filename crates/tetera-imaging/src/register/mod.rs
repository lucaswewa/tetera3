//! Image registration (P3.01, ADR-0040): how far one image's content has moved in another, to
//! a tenth of a pixel, by phase correlation (Kuglin and Hines, 1975), and how sure that is. The
//! camera–stage mapping (P3.02) and the stage's measurements (P3.05) are built on it.
//!
//! **What it reads:** one grey plane of each image: a grey image as it is, a Bayer mosaic's
//! green, each 2 × 2 tile's two greens' mean, and an RGB image's luminance. Each plane is
//! brought to a square of a power of two, [`Options::size`] across: cut from its middle, or
//! first binned by the largest whole number that leaves its shorter side at least the square
//! ([`Fit`]).
//!
//! **One pass,** [`phase_correlate`]: each square less its mean, under a Hann window, so its
//! edges don't correlate; the shift of the second's content against the first's is the peak
//! of the inverse transform of `F₂ · F₁* / |F₂ · F₁*|`, each frequency's phase alone. The
//! cross-power spectrum is weighted by a raised cosine falling to 0 at a quarter of a cycle a
//! pixel: beyond, its phases are mostly noise's, and the smoother peak suits the parabola
//! that refines it, through the peak and its two neighbours along each axis. A peak past the
//! middle wraps to a negative shift.
//!
//! **Two passes,** [`register`]: the second over the planes' overlap at the whole pixels the
//! first found, within the square, so that content one plane shows and the other doesn't
//! won't pull the fraction. The overlap is windowed as it is and laid in a square of zeros.
//!
//! **How sure,** [`Shift::ratio`]: the peak against the highest of the rest, beyond its reach.
//! Two images of the same scene give a peak several times the rest; two of nothing, or of a
//! pattern that repeats, give peaks of a height, and [`Shift::is_sure`] says no.
//!
//! **Its range:** a shift up to a quarter of the square is found, each way; the square's
//! content must be in both images, mostly. The shift is in the images' own pixels: a mosaic's
//! sites, so the plane's tiles count twice, and its binning on top.
//!
//! **What moves and what stays:** registration finds the shift of what the images show. A
//! pattern fixed in the image, a sensor's or dust on the optics, correlates where it lies,
//! at no shift, and on a field with nothing else in it is what registration finds.
//!
//! Ported from Tetera's `register.rs` (P1.18b), on microscope's radix-2 Fourier transform
//! ([`fft`], its ADR-0023) and its square of a power of two cut from the middle or shrunk to.
//!
//! ```
//! use tetera_imaging::Image;
//! use tetera_imaging::register::{Options, register_images};
//!
//! # fn main() -> tetera_core::Result<()> {
//! // Blobs, and the same moved 5.5 pixels right and 3 up.
//! let blobs = [(40.0, 50.0, 6.0), (80.0, 30.0, 4.0), (70.0, 90.0, 8.0), (30.0, 100.0, 5.0),
//!     (95.0, 70.0, 3.0), (55.0, 20.0, 5.0), (20.0, 35.0, 4.0), (100.0, 105.0, 6.0)];
//! let texture = |dx: f64, dy: f64| {
//!     Image::from_fn(128, 128, 1, |x, y, _| {
//!         let (x, y) = (f64::from(x) - dx, f64::from(y) - dy);
//!         let v: f64 = (blobs.iter())
//!             .map(|(bx, by, r)| (-((x - bx).powi(2) + (y - by).powi(2)) / (2.0 * r * r)).exp())
//!             .sum();
//!         (100.0 + 80.0 * v) as f32
//!     })
//! };
//! let (first, second) = (texture(0.0, 0.0)?, texture(5.5, -3.0)?);
//! let shift = register_images(first.view(), second.view(), &Options::default())?;
//! assert!((shift.x - 5.5).abs() < 0.1 && (shift.y + 3.0).abs() < 0.1, "{shift:?}");
//! assert!(shift.is_sure());
//! # Ok(())
//! # }
//! ```

pub mod fft;
pub(crate) mod plane;
#[cfg(test)]
pub(crate) mod testing;

use crate::image::{ImageRef, Integer, Sample};
use crate::mosaic::MosaicRef;
use fft::{Complex, fft2};
use plane::{Colour, Source};
use rayon::prelude::*;
use tetera_core::frame::PixelView;
use tetera_core::{Error, Rect, Result};

/// The least square registered, pixels each way: room for the peak, its reach either side,
/// and the rest beyond.
pub const MIN_SIZE: u32 = 2 * PEAK_REACH as u32 + 2;

/// The largest square registered, pixels each way.
pub const MAX_SIZE: u32 = 1_024;

/// How far from the peak, pixels each way, the next highest is looked for beyond.
pub const PEAK_REACH: usize = 3;

/// How far the cross-power spectrum's weight reaches, cycles a pixel: a raised cosine from 1
/// at none to 0 here.
pub const SPECTRAL_REACH: f64 = 0.25;

/// The least [`Shift::ratio`] that [`Shift::is_sure`] takes: the peak at least this many
/// times the rest's highest.
pub const SURE: f64 = 2.0;

/// The share of the cross-power spectrum's largest value below which a frequency's power is
/// only the transform's rounding, and taken as none. On squares of 256 and 1,024 across, of
/// stripes, checks, blobs and ramps, the rounding left at most 10⁻³⁰ of it, and the images'
/// own content at least 10⁻²⁵, down to their values' rounding to `f32`. A camera's frame
/// has noise at every frequency, far above either.
const ROUNDING: f64 = 1e-26;

/// How the images are registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The square's side, pixels of the plane: a power of two from [`MIN_SIZE`] to
    /// [`MAX_SIZE`]. A plane too small for it takes the largest power of two it holds.
    pub size: u32,
    /// How each plane is brought to the square.
    pub fit: Fit,
}

impl Default for Options {
    /// 256 pixels each way, binned to: the whole field, a few milliseconds a pair.
    fn default() -> Self {
        Self {
            size: 256,
            fit: Fit::Bin,
        }
    }
}

impl Options {
    /// Whether they are options registration takes.
    pub fn check(&self) -> Result<()> {
        if !self.size.is_power_of_two() || !(MIN_SIZE..=MAX_SIZE).contains(&self.size) {
            return Err(Error::invalid_argument(format!(
                "a square of {} pixels: a power of two from {MIN_SIZE} to {MAX_SIZE}",
                self.size
            )));
        }
        Ok(())
    }
}

/// How a plane is brought to the square.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Fit {
    /// The square cut from its middle, at its own pixels: the most precise, over the middle
    /// alone, so its range is a quarter of the square.
    Cut,
    /// Binned first by the largest whole number that leaves its shorter side at least the
    /// square, each pixel the mean of its block, then the square cut from its middle: most
    /// of the field, and a range of a quarter of it.
    #[default]
    Bin,
}

/// What registration found: how far the second image's content has moved from where it is in
/// the first, so that the second at (x, y) shows what the first does at (x − [`Shift::x`],
/// y − [`Shift::y`]); and how sure that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shift {
    /// Rightwards, the images' pixels.
    pub x: f64,
    /// Downwards, the images' pixels.
    pub y: f64,
    /// The correlation's peak: 1 for two squares alike, falling as less of them is alike, and
    /// 0 for two with nothing in them.
    pub peak: f64,
    /// The peak against the highest of the rest of the correlation, beyond [`PEAK_REACH`]
    /// pixels of it either way: how sure the shift is.
    pub ratio: f64,
}

impl Shift {
    /// Whether it is sure: its [`Shift::ratio`] at least [`SURE`]. Not on two images of
    /// nothing, nor of a pattern that repeats, whose shift is known only to its period.
    pub fn is_sure(&self) -> bool {
        self.ratio >= SURE
    }
}

/// The shift of `second`'s content from `first`'s, two frames of the same size and kind: a
/// Bayer mosaic's green, grey as it is, or RGB's and RGBA's luminance, in bytes, 16-bit words
/// or planes of floats. In the frames' pixels.
pub fn register<F: PixelView + Sync, G: PixelView + Sync>(
    first: &F,
    second: &G,
    options: &Options,
) -> Result<Shift> {
    two_passes(
        &Source::of_frame(first)?,
        &Source::of_frame(second)?,
        options,
    )
}

/// The shift of `second`'s content from `first`'s, two mosaics of the same size, by their
/// greens. In the mosaics' sites.
pub fn register_mosaics<S: Integer>(
    first: MosaicRef<'_, S>,
    second: MosaicRef<'_, S>,
    options: &Options,
) -> Result<Shift> {
    two_passes(
        &Source::of_mosaic(first),
        &Source::of_mosaic(second),
        options,
    )
}

/// The shift of `second`'s content from `first`'s, two images of the same size and
/// channels: grey as they are, RGB and RGBA by their luminance. In the images' pixels.
pub fn register_images<T: Sample>(
    first: ImageRef<'_, T>,
    second: ImageRef<'_, T>,
    options: &Options,
) -> Result<Shift> {
    two_passes(
        &Source::of_image(first)?,
        &Source::of_image(second)?,
        options,
    )
}

/// Registration in two passes, of two images' planes, as `options` say.
fn two_passes(first: &Source<'_>, second: &Source<'_>, options: &Options) -> Result<Shift> {
    options.check()?;
    if !first.is_like(second) {
        return Err(Error::invalid_argument(format!(
            "{} and {}: registered alike",
            first.describe(),
            second.describe()
        )));
    }
    let (w, h) = first.plane_size();
    let bin = match options.fit {
        Fit::Cut => 1,
        Fit::Bin => (w.min(h) / options.size).max(1),
    };
    let a = first.plane(Colour::Luminance, bin)?;
    let b = second.plane(Colour::Luminance, bin)?;
    let n = options
        .size
        .min(floor_power_of_two(a.width().min(a.height())));
    if n < MIN_SIZE {
        return Err(Error::invalid_argument(format!(
            "{}: too small to register, its plane {} × {}, {MIN_SIZE} each way at the least",
            first.describe(),
            a.width(),
            a.height()
        )));
    }
    let shift = planes(a.view(), b.view(), n)?;
    let scale = f64::from(first.scale() * bin);
    Ok(Shift {
        x: shift.x * scale,
        y: shift.y * scale,
        ..shift
    })
}

/// The largest power of two no larger than `n`, or 0.
fn floor_power_of_two(n: u32) -> u32 {
    match n {
        0 => 0,
        n => 1 << (u32::BITS - 1 - n.leading_zeros()),
    }
}

/// The shift between two planes of the same size, in their pixels: phase correlation of their
/// middle squares, `n` each way, then of their overlap at the whole pixels that found. Its
/// peak and ratio are the first pass's.
fn planes(first: ImageRef<'_, f32>, second: ImageRef<'_, f32>, n: u32) -> Result<Shift> {
    let (w, h) = (first.width(), first.height());
    let middle = Rect::new((w - n) / 2, (h - n) / 2, n, n);
    let whole = phase_correlate(first.crop(middle)?, second.crop(middle)?)?;
    let s = [whole.x.round() as i64, whole.y.round() as i64];
    let Some([a, b]) = aligned(w, h, n, s) else {
        return Ok(whole);
    };
    let fine = phase_correlate(first.crop(a)?, second.crop(b)?)?;
    Ok(Shift {
        x: s[0] as f64 + fine.x,
        y: s[1] as f64 + fine.y,
        ..whole
    })
}

/// Where the second pass compares two planes of `w × h`, the second's content moved `s` whole
/// pixels: the first's region that the second shows too, at most `n` each way and as near the
/// planes' middle as it can be, and the second's, `s` from it. None if the overlap is under
/// [`MIN_SIZE`] either way.
fn aligned(w: u32, h: u32, n: u32, s: [i64; 2]) -> Option<[Rect; 2]> {
    // Along an axis of `len`: where the first's part starts, where the second's does, and
    // their length.
    let along = |len: u32, s: i64| -> Option<(i64, i64, i64)> {
        let len = i64::from(len);
        let (lo, hi) = ((-s).max(0), (len - s).min(len));
        let m = (hi - lo).min(i64::from(n));
        if m < i64::from(MIN_SIZE) {
            return None;
        }
        let start = ((len - m) / 2).clamp(lo, hi - m);
        Some((start, start + s, m))
    };
    let (ax, bx, mx) = along(w, s[0])?;
    let (ay, by, my) = along(h, s[1])?;
    let rect = |x: i64, y: i64| Rect::new(x as u32, y as u32, mx as u32, my as u32);
    Some([rect(ax, ay), rect(bx, by)])
}

/// One pass of phase correlation: the shift of `second`'s content from `first`'s, two grey
/// images of the same size, at least [`MIN_SIZE`] each way, in their pixels. Each is taken
/// less its mean, under a Hann window over its own size, and laid in the least square of a
/// power of two that holds it, zeros around it.
pub fn phase_correlate(first: ImageRef<'_, f32>, second: ImageRef<'_, f32>) -> Result<Shift> {
    let (w, h) = (first.width(), first.height());
    if (w, h) != (second.width(), second.height()) {
        return Err(Error::invalid_argument(format!(
            "images of {w} × {h} and {} × {}: the same size to correlate",
            second.width(),
            second.height()
        )));
    }
    if first.channels() != 1 || second.channels() != 1 {
        return Err(Error::invalid_argument(
            "phase correlation takes grey images, of one channel",
        ));
    }
    if w < MIN_SIZE || h < MIN_SIZE {
        return Err(Error::invalid_argument(format!(
            "a {w} × {h} image: too small to register, {MIN_SIZE} each way at the least"
        )));
    }
    let n = w.max(h).next_power_of_two() as usize;
    let window = hann(w as usize, h as usize);
    let mut a = windowed(first, &window, n);
    let b = {
        let mut b = windowed(second, &window, n);
        fft2(&mut b, n, false)?;
        b
    };
    fft2(&mut a, n, false)?;
    // The cross-power spectrum, and its largest value.
    let most = a
        .par_iter_mut()
        .zip(b.par_iter())
        .map(|(x, y)| {
            *x = *y * x.conj();
            x.norm()
        })
        .reduce(|| 0.0, f64::max);
    // Each frequency's phase alone, weighted towards the low frequencies. One with no power,
    // or only rounding's, stays none and weighs nothing: whitened, the rounding at a
    // frequency the images have nothing at would weigh as much as what they show.
    let floor = most * ROUNDING;
    let weight = spectral(n);
    let total: f64 = a
        .par_chunks_mut(n)
        .enumerate()
        .map(|(ky, row)| {
            let mut total = 0.0;
            for (kx, x) in row.iter_mut().enumerate() {
                let norm = x.norm();
                *x = if norm > floor {
                    let w = weight[kx] * weight[ky];
                    total += w;
                    x.scale(w / norm)
                } else {
                    Complex::default()
                };
            }
            total
        })
        .collect::<Vec<f64>>()
        .iter()
        .sum();
    fft2(&mut a, n, true)?;
    // The surface, 1 at the peak for two images alike.
    let scale = if total > 0.0 { 1.0 / total } else { 0.0 };
    let surface: Vec<f64> = a.iter().map(|c| c.re * scale).collect();
    Ok(peak(&surface, n))
}

/// The shift, peak and ratio of a correlation's `surface`, `n × n`.
fn peak(surface: &[f64], n: usize) -> Shift {
    // The first of equal peaks: a flat field's are all 0, and its shift none.
    let (k, top) =
        surface
            .iter()
            .copied()
            .enumerate()
            .fold((0, f64::NEG_INFINITY), |best, next| {
                if next.1 > best.1 { next } else { best }
            });
    let (px, py) = (k % n, k / n);
    let at = |x: usize, y: usize| surface[y * n + x];
    let dx = fraction(at((px + n - 1) % n, py), top, at((px + 1) % n, py));
    let dy = fraction(at(px, (py + n - 1) % n), top, at(px, (py + 1) % n));
    let next = next_highest(surface, n, px, py);
    Shift {
        x: wrapped(px, n) + dx,
        y: wrapped(py, n) + dy,
        peak: top,
        ratio: top / next.max(f64::EPSILON),
    }
}

/// Where the peak really is, between −½ and ½ a pixel from its highest value `middle`: the top
/// of the parabola through it and its neighbours, `before` and `after`. None from a flat top.
fn fraction(before: f64, middle: f64, after: f64) -> f64 {
    let curve = before - 2.0 * middle + after;
    if curve < 0.0 {
        0.5 * (before - after) / curve
    } else {
        0.0
    }
}

/// The highest of `surface`, `n × n`, more than [`PEAK_REACH`] pixels from (`px`, `py`) along
/// x or along y, the surface wrapping round each way.
fn next_highest(surface: &[f64], n: usize, px: usize, py: usize) -> f64 {
    // Within reach of the peak along an axis, the short way round.
    let near = |a: usize, b: usize| {
        let d = a.abs_diff(b);
        d.min(n - d) <= PEAK_REACH
    };
    surface
        .iter()
        .enumerate()
        .filter(|(i, _)| !(near(i % n, px) && near(i / n, py)))
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max)
}

/// A peak at `p` of `n` as a shift: past the middle, the other way.
fn wrapped(p: usize, n: usize) -> f64 {
    if p > n / 2 {
        p as f64 - n as f64
    } else {
        p as f64
    }
}

/// Each frequency's weight along an axis of `n`, in the transform's order: a raised cosine
/// from 1 at none to 0 at [`SPECTRAL_REACH`] cycles a pixel.
fn spectral(n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let f = i.min(n - i) as f64 / n as f64;
            if f >= SPECTRAL_REACH {
                0.0
            } else {
                (std::f64::consts::PI * f / (2.0 * SPECTRAL_REACH))
                    .cos()
                    .powi(2)
            }
        })
        .collect()
}

/// A Hann window over `w × h`: each pixel's weight, its column's times its row's, falling to
/// near 0 at the edges, evenly either side of the middle.
fn hann(w: usize, h: usize) -> Vec<f64> {
    let along = |n: usize| -> Vec<f64> {
        (0..n)
            .map(|i| {
                let t = (i as f64 + 0.5) / n as f64;
                0.5 - 0.5 * (std::f64::consts::TAU * t).cos()
            })
            .collect()
    };
    let (x, y) = (along(w), along(h));
    (0..w * h).map(|k| x[k % w] * y[k / w]).collect()
}

/// `image` less its mean, under `window`, as complex values in the top left of an `n × n`
/// square of zeros.
fn windowed(image: ImageRef<'_, f32>, window: &[f64], n: usize) -> Vec<Complex> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let sum: f64 = image
        .rows()
        .map(|row| row.iter().map(|v| f64::from(*v)).sum::<f64>())
        .sum();
    let mean = sum / (w * h) as f64;
    let mut square = vec![Complex::default(); n * n];
    square
        .par_chunks_mut(n)
        .take(h)
        .enumerate()
        .for_each(|(y, out)| {
            let row = image.row(y as u32);
            let weights = &window[y * w..(y + 1) * w];
            for ((o, v), w) in out.iter_mut().zip(row).zip(weights) {
                *o = Complex::new((f64::from(*v) - mean) * w, 0.0);
            }
        });
    square
}

#[cfg(test)]
mod tests;
