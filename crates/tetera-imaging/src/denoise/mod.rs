//! Denoising (P3.07, ADR-0046): the mean of the last frames, and the bilateral filter
//! (Tomasi and Manduchi, 1998), the edge-preserving spatial filter. Each is the CPU's
//! reference of an ISP node the live view can run, whose kernels are `tetera-compute`'s
//! `kernels::isp`. Ported from Tetera's `denoise.rs` (its P1.07a), on images of bytes or
//! words, grey or RGB, as the live view has them after it resizes its frames.
//!
//! - **The temporal mean** is the exact mean of the last `min(n, window)` frames since its
//!   window last started: a 32-bit sum of each sample over the window, and its mean rounded
//!   halves up, `(s + n/2) / n`. A frame of another size or channels starts it again, and so
//!   does whatever its caller says, such as the stage moving, so that it never blends two
//!   views.
//! - **The bilateral filter** weighs each neighbour, within ⌈2σs⌉ of the pixel either way,
//!   by a spatial weight and a range weight, each from a table made here once, in
//!   1/32768ths ([`BILATERAL_ONE`]): the spatial by the neighbour's distance, the range by
//!   its difference from the pixel, an RGB pixel's `(|ΔR| + 2|ΔG| + |ΔB|) / 4`. Their
//!   products are summed in 64 bits and divided once, rounded halves up; the image's edges
//!   are mirrored, without repeating the edge.
//!
//! ```
//! use tetera_imaging::Image;
//! use tetera_imaging::denoise::{Bilateral, TemporalMean, bilateral};
//!
//! # fn main() -> tetera_core::Result<()> {
//! let mut mean = TemporalMean::new(2)?;
//! let a = Image::new(2, 1, 1, vec![10u16, 100])?;
//! let b = Image::new(2, 1, 1, vec![21u16, 100])?;
//! assert_eq!(mean.push(a.view())?.samples(), [10, 100]);
//! assert_eq!(mean.push(b.view())?.samples(), [16, 100], "15.5 rounds up");
//!
//! // A flat field stays flat, and a step far beyond the range σ stays a step.
//! let filter = Bilateral::new(1.0, 40.0)?;
//! let step = Image::new(8, 4, 1, [500u16, 500, 500, 500, 900, 900, 900, 900].repeat(4))?;
//! assert_eq!(bilateral(step.view(), &filter)?.samples(), step.samples());
//! # Ok(())
//! # }
//! ```

use crate::image::channels_text;
use crate::{Image, ImageMut, ImageRef, Integer, mirror};
use rayon::iter::ParallelIterator;
use std::collections::VecDeque;
use tetera_core::{Error, Result};

#[cfg(test)]
mod tests;

/// The most frames the temporal mean's window holds.
pub const MAX_WINDOW: u32 = 64;

/// A weight of 1 in the bilateral filter's tables: 1/32768ths.
pub const BILATERAL_ONE: u16 = 32_768;

/// The bilateral filter's largest radius, pixels: ⌈2σs⌉ for the largest spatial σ it takes,
/// [`MOST_SIGMA_SPATIAL`].
pub const MAX_RADIUS: u32 = 7;

/// The largest spatial σ the bilateral filter takes, pixels.
pub const MOST_SIGMA_SPATIAL: f64 = 3.5;

/// The range table's entries: a weight for each difference a 16-bit sample can make.
pub const RANGE_ENTRIES: usize = 65_536;

/// The mean of the last frames: the exact mean of the most recent `min(n, window)` frames
/// since its window last started.
#[derive(Debug, Clone)]
pub struct TemporalMean<T> {
    window: usize,
    shape: Option<(u32, u32, u8)>,
    frames: VecDeque<Vec<T>>,
    sum: Vec<u32>,
}

/// Checks `window` is a window the mean holds.
pub fn check_window(window: u32) -> Result<()> {
    if !(1..=MAX_WINDOW).contains(&window) {
        return Err(Error::invalid_argument(format!(
            "a temporal mean's window holds 1 to {MAX_WINDOW} frames, not {window}"
        )));
    }
    Ok(())
}

impl<T: Integer> TemporalMean<T> {
    /// An empty window of up to `window` frames, 1 to [`MAX_WINDOW`].
    pub fn new(window: u32) -> Result<Self> {
        check_window(window)?;
        Ok(Self {
            window: window as usize,
            shape: None,
            frames: VecDeque::new(),
            sum: Vec::new(),
        })
    }

    /// The frames it holds now.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Empties it: the next frame starts a new window.
    pub fn reset(&mut self) {
        self.frames.clear();
        self.sum.clear();
        self.shape = None;
    }

    /// `frame` into the window, and the window's mean, packed. A frame of another size or
    /// channels than the window's starts it again first.
    pub fn push(&mut self, frame: ImageRef<'_, T>) -> Result<Image<T>> {
        let shape = (frame.width(), frame.height(), frame.channels());
        if self.shape != Some(shape) {
            self.reset();
            self.shape = Some(shape);
            self.sum = vec![0; frame.width() as usize * frame.height() as usize * shape.2 as usize];
        }
        let oldest = match self.frames.len() == self.window {
            true => self.frames.pop_front(),
            false => None,
        };
        let n = (self.frames.len() + 1) as u32;
        let packed = frame.to_image();
        let mut out = Image::zeroed(shape.0, shape.1, shape.2)?;
        let row = shape.0 as usize * usize::from(shape.2);
        {
            let (sums, samples) = (&mut self.sum, packed.samples());
            let mut sums = sums.chunks_mut(row.max(1));
            let mut view = out.view_mut();
            for y in 0..shape.1 {
                let sum = sums.next().unwrap_or_default();
                let start = y as usize * row;
                let old = oldest.as_deref().map(|o| &o[start..start + row]);
                let new = &samples[start..start + row];
                let out_row = view.row_mut(y);
                for (i, (s, (o, &v))) in sum.iter_mut().zip(out_row.iter_mut().zip(new)).enumerate()
                {
                    let gone = old.map_or(0, |old| old[i].into());
                    *s = *s + Into::<u32>::into(v) - gone;
                    *o = T::saturating_from((*s + n / 2) / n);
                }
            }
        }
        self.frames.push_back(packed.into_samples());
        Ok(out)
    }
}

/// The bilateral filter's parameters and tables.
#[derive(Debug, Clone, PartialEq)]
pub struct Bilateral {
    sigma_spatial: f64,
    sigma_range: f64,
    radius: u32,
    spatial: Vec<u16>,
    range: Vec<u16>,
}

impl Bilateral {
    /// The filter with spatial σ `sigma_spatial`, pixels, above 0 and at most
    /// [`MOST_SIGMA_SPATIAL`], so that its radius, ⌈2σs⌉, is at most [`MAX_RADIUS`]; and range
    /// σ `sigma_range`, in the image's own counts, above 0.
    pub fn new(sigma_spatial: f64, sigma_range: f64) -> Result<Self> {
        if !(sigma_spatial > 0.0 && sigma_spatial <= MOST_SIGMA_SPATIAL)
            || !(sigma_range > 0.0 && sigma_range.is_finite())
        {
            return Err(Error::invalid_argument(format!(
                "a bilateral filter takes a spatial σ above 0 and at most {MOST_SIGMA_SPATIAL} \
                 pixels, and a range σ above 0, not {sigma_spatial} and {sigma_range}"
            )));
        }
        let radius = (2.0 * sigma_spatial).ceil() as u32;
        let one = f64::from(BILATERAL_ONE);
        let r = radius as i32;
        let spatial = (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| f64::from(dx * dx + dy * dy)))
            .map(|d2| (one * (-d2 / (2.0 * sigma_spatial * sigma_spatial)).exp()).round() as u16)
            .collect();
        let range = (0..RANGE_ENTRIES)
            .map(|d| {
                (one * (-(d as f64).powi(2) / (2.0 * sigma_range * sigma_range)).exp()).round()
                    as u16
            })
            .collect();
        Ok(Self {
            sigma_spatial,
            sigma_range,
            radius,
            spatial,
            range,
        })
    }

    /// Its radius, ⌈2σs⌉.
    pub fn radius(&self) -> u32 {
        self.radius
    }

    /// Its spatial weights, `(2 × radius + 1)²` in 1/32768ths, row by row.
    pub fn spatial(&self) -> &[u16] {
        &self.spatial
    }

    /// Its range weights, one for each difference from 0 to 65,535, in 1/32768ths.
    pub fn range(&self) -> &[u16] {
        &self.range
    }

    /// Its σs, spatial and range.
    pub fn sigmas(&self) -> (f64, f64) {
        (self.sigma_spatial, self.sigma_range)
    }

    /// Checks it takes an image of `width × height` of `channels`: grey or RGB, larger than
    /// its radius each way, so that its edges mirror.
    pub fn check(&self, width: u32, height: u32, channels: u8) -> Result<()> {
        if !matches!(channels, 1 | 3) {
            return Err(Error::invalid_argument(format!(
                "the bilateral filter takes grey or RGB, not {}",
                channels_text(channels)
            )));
        }
        if width <= self.radius || height <= self.radius {
            return Err(Error::invalid_argument(format!(
                "a bilateral filter of radius {} needs an image larger than that, not \
                 {width} × {height}",
                self.radius
            )));
        }
        Ok(())
    }
}

/// `frame` through the bilateral filter `filter`: a new image, packed.
pub fn bilateral<T: Integer>(frame: ImageRef<'_, T>, filter: &Bilateral) -> Result<Image<T>> {
    let mut out = Image::zeroed(frame.width(), frame.height(), frame.channels())?;
    bilateral_into(frame, filter, out.view_mut())?;
    Ok(out)
}

/// `frame` through the bilateral filter `filter`, into `out`, of its size and channels.
pub fn bilateral_into<T: Integer>(
    frame: ImageRef<'_, T>,
    filter: &Bilateral,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    let (w, h, c) = (frame.width(), frame.height(), frame.channels());
    filter.check(w, h, c)?;
    out.expect("the bilateral filter", w, h, c)?;
    let (wi, hi, c) = (w as i32, h as i32, usize::from(c));
    let r = filter.radius as i32;
    let side = (2 * r + 1) as usize;
    let at = |px: i32, py: i32| -> &[T] {
        let x = mirror(px, wi) as usize;
        &frame.row(mirror(py, hi) as u32)[x * c..x * c + c]
    };
    out.par_rows().for_each(|(y, row)| {
        let y = y as i32;
        for x in 0..wi {
            let centre = at(x, y);
            let (mut acc, mut total) = ([0u64; 3], 0u64);
            for ny in y - r..=y + r {
                for nx in x - r..=x + r {
                    let p = at(nx, ny);
                    let diff = |k: usize| Into::<u32>::into(p[k]).abs_diff(centre[k].into());
                    let d = match c {
                        3 => (diff(0) + 2 * diff(1) + diff(2)) / 4,
                        _ => diff(0),
                    };
                    let ws = filter.spatial[(ny - y + r) as usize * side + (nx - x + r) as usize];
                    let weight = u64::from(ws) * u64::from(filter.range[d as usize]);
                    total += weight;
                    for (a, &v) in acc.iter_mut().zip(p) {
                        *a += weight * u64::from(Into::<u32>::into(v));
                    }
                }
            }
            for (k, &a) in acc.iter().take(c).enumerate() {
                row[x as usize * c + k] = T::saturating_from(((a + total / 2) / total) as u32);
            }
        }
    });
    Ok(())
}
