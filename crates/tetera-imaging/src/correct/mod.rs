//! The corrections of the sensor and the optics (P3.06): a master dark subtracted, and a
//! master flat divided out, from a mosaic's sites or an image's samples. They are the CPU's
//! reference of the ISP's `dark` and `flat` steps, whose kernels are `tetera-compute`'s
//! `kernels::correct`. Ported from Tetera's `correct.rs`.
//!
//! - **Dark subtraction** takes a master dark away, sample by sample, clamped at zero: what
//!   the sensor gives with no light, which is its offset, its dark current and its hot
//!   pixels.
//! - **The flat field** evens out what the optics and the light make uneven: vignetting, the
//!   light's unevenness, and dust on the optics. Its gains come from a master flat, already
//!   less its dark. Each sample's gain is its class's mean over its own value, so that an
//!   even field, corrected, is even again. A mosaic's classes are the four sites of its
//!   2 × 2 tile, and an image's are its channels.
//! - **Gains are fixed point,** in 1/4096ths ([`GAIN_ONE`]), so that a kernel repeats them
//!   bit for bit: `(v · g + 2048) >> 12`, in 32 bits, clamped to the frame's full scale.
//!   The gains are made once, on the host, in floating point; only their use runs on each
//!   frame.
//! - **A sample below [`GUARD`] of its class's mean** keeps a gain of 1, rather than one that
//!   would amplify its noise without bound. Such a sample is a dead pixel, or a speck of
//!   dust that blocks the light.
//!
//! ```
//! use tetera_imaging::correct::{GAIN_ONE, flatten, image_gains, subtract};
//! use tetera_imaging::Image;
//!
//! # fn main() -> tetera_core::Result<()> {
//! // A grey frame with an offset of 100, and its corners darker.
//! let frame = Image::new(2, 2, 1, vec![500u16, 900, 900, 500])?;
//! let dark = Image::filled(2, 2, 1, 100u16)?;
//! let less = subtract(frame.view(), dark.view())?;
//! assert_eq!(less.samples(), [400, 800, 800, 400]);
//!
//! // The flat field of that frame itself evens it out.
//! let gains = image_gains(less.view())?;
//! assert_eq!(gains.samples(), [6_144, 3_072, 3_072, 6_144]);
//! assert_eq!(gains.samples()[1], GAIN_ONE * 3 / 4);
//! let even = flatten(less.view(), gains.view(), 4_095)?;
//! assert_eq!(even.samples(), [600, 600, 600, 600]);
//! # Ok(())
//! # }
//! ```

use crate::image::channels_text;
use crate::{Image, ImageMut, ImageRef, Integer, MosaicRef};
use rayon::iter::ParallelIterator;
use tetera_core::frame::Channel;
use tetera_core::{Error, Result};

#[cfg(test)]
mod tests;

/// A gain of 1, in the flat field's fixed point: 1/4096ths.
pub const GAIN_ONE: u16 = 4_096;

/// The flat field's fixed point's bits: a gain is `g / 2^12`.
pub const GAIN_BITS: u32 = 12;

/// A sample below this share of its class's mean in the master flat keeps a gain of 1.
pub const GUARD: f64 = 0.05;

/// Checks `b`, which `what` names, is `a`'s size and channels.
fn same_shape<A: Integer, B: Integer>(
    what: &str,
    a: &ImageRef<'_, A>,
    b: &ImageRef<'_, B>,
) -> Result<()> {
    if (a.width(), a.height(), a.channels()) != (b.width(), b.height(), b.channels()) {
        return Err(Error::invalid_argument(format!(
            "{what} is {} × {} of {}, but the frame is {} × {} of {}",
            b.width(),
            b.height(),
            channels_text(b.channels()),
            a.width(),
            a.height(),
            channels_text(a.channels())
        )));
    }
    Ok(())
}

/// `frame` less `dark`, sample by sample, clamped at zero: a new image, packed.
pub fn subtract<T: Integer>(frame: ImageRef<'_, T>, dark: ImageRef<'_, T>) -> Result<Image<T>> {
    let mut out = Image::zeroed(frame.width(), frame.height(), frame.channels())?;
    subtract_into(frame, dark, out.view_mut())?;
    Ok(out)
}

/// `frame` less `dark`, sample by sample, clamped at zero, into `out`, of `frame`'s size and
/// channels. A dark of another size or channels is refused.
pub fn subtract_into<T: Integer>(
    frame: ImageRef<'_, T>,
    dark: ImageRef<'_, T>,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    same_shape("the dark", &frame, &dark)?;
    out.expect(
        "dark subtraction",
        frame.width(),
        frame.height(),
        frame.channels(),
    )?;
    out.par_rows().for_each(|(y, row)| {
        for ((o, &v), &d) in row.iter_mut().zip(frame.row(y)).zip(dark.row(y)) {
            *o = if v > d { sub(v, d) } else { T::default() };
        }
    });
    Ok(())
}

/// `v − d`, for `v` above `d`.
fn sub<T: Integer>(v: T, d: T) -> T {
    let (v, d): (u32, u32) = (v.into(), d.into());
    T::saturating_from(v - d)
}

/// `frame` times `gains`, in 1/4096ths, rounded halves up and clamped to `max`: a new image,
/// packed.
pub fn flatten<T: Integer>(
    frame: ImageRef<'_, T>,
    gains: ImageRef<'_, u16>,
    max: u32,
) -> Result<Image<T>> {
    let mut out = Image::zeroed(frame.width(), frame.height(), frame.channels())?;
    flatten_into(frame, gains, max, out.view_mut())?;
    Ok(out)
}

/// `frame` times `gains`, in 1/4096ths, rounded halves up and clamped to `max`, its full
/// scale, into `out`, of `frame`'s size and channels: `min((v · g + 2048) >> 12, max)`, in
/// 32 bits, which a product of two 16-bit values and the half fits. Gains of another size
/// or channels are refused.
pub fn flatten_into<T: Integer>(
    frame: ImageRef<'_, T>,
    gains: ImageRef<'_, u16>,
    max: u32,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    same_shape("the flat field", &frame, &gains)?;
    out.expect(
        "the flat field",
        frame.width(),
        frame.height(),
        frame.channels(),
    )?;
    out.par_rows().for_each(|(y, row)| {
        for ((o, &v), &g) in row.iter_mut().zip(frame.row(y)).zip(gains.row(y)) {
            *o = T::saturating_from(gained(v.into(), g, max));
        }
    });
    Ok(())
}

/// `v` times the gain `g`, in 1/4096ths, rounded halves up and clamped to `max`.
fn gained(v: u32, g: u16, max: u32) -> u32 {
    let half = 1u32 << (GAIN_BITS - 1);
    ((v * u32::from(g) + half) >> GAIN_BITS).min(max)
}

/// The flat field of `flat`, a master flat already less its dark: each site's gain, in
/// 1/4096ths, its colour's mean over its own value, as one channel of `flat`'s size. Its
/// colours are the four sites of the 2 × 2 tile: red, the two greens and blue. A site below
/// [`GUARD`] of its colour's mean keeps a gain of 1, and a gain past the largest a gain
/// holds, just under 16, is held there. A colour whose mean is below 1 is refused: it can't
/// even out a frame.
pub fn mosaic_gains<S: Integer>(flat: MosaicRef<'_, S>) -> Result<Image<u16>> {
    let layout = *flat.layout();
    let class = |x: u32, y: u32, _: usize| match layout.channel_at(x, y) {
        Channel::Red => 0,
        Channel::GreenOnRed => 1,
        Channel::GreenOnBlue => 2,
        Channel::Blue => 3,
    };
    let names = ["red", "green on red rows", "green on blue rows", "blue"];
    gains(flat.sites(), &names, class)
}

/// The flat field of `flat`, an image already less its dark: each sample's gain, in
/// 1/4096ths, its channel's mean over its own value, of `flat`'s size and channels. A
/// sample below [`GUARD`] of its channel's mean keeps a gain of 1, and a gain past the
/// largest a gain holds is held there. A channel whose mean is below 1 is refused.
pub fn image_gains<T: Integer>(flat: ImageRef<'_, T>) -> Result<Image<u16>> {
    let names: Vec<String> = match flat.channels() {
        1 => vec!["grey".to_owned()],
        3 => ["red", "green", "blue"].map(str::to_owned).to_vec(),
        n => (1..=n).map(|c| format!("channel {c}")).collect(),
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    gains(flat, &names, |_, _, c| c)
}

/// The gains of `flat`, its samples in the classes `names` names, `class` giving the class
/// of the sample of channel `c` of pixel (`x`, `y`).
fn gains<T: Integer>(
    flat: ImageRef<'_, T>,
    names: &[&str],
    class: impl Fn(u32, u32, usize) -> usize,
) -> Result<Image<u16>> {
    let c = usize::from(flat.channels());
    let mut sums = vec![0u64; names.len()];
    let mut counts = vec![0u64; names.len()];
    for y in 0..flat.height() {
        for (i, &v) in flat.row(y).iter().enumerate() {
            let k = class(i as u32 / c as u32, y, i % c);
            let v: u32 = v.into();
            sums[k] += u64::from(v);
            counts[k] += 1;
        }
    }
    let mut means = vec![0f64; names.len()];
    for (k, name) in names.iter().enumerate() {
        if counts[k] == 0 {
            continue;
        }
        means[k] = sums[k] as f64 / counts[k] as f64;
        if means[k] < 1.0 {
            return Err(Error::invalid_argument(format!(
                "the flat's {name} samples are dark, a mean of {:.2}: it can't even out a frame",
                means[k]
            )));
        }
    }
    let (w, h) = (flat.width(), flat.height());
    let mut out = Image::zeroed(w, h, flat.channels())?;
    {
        let mut view = out.view_mut();
        for y in 0..h {
            let row = view.row_mut(y);
            for (i, (o, &v)) in row.iter_mut().zip(flat.row(y)).enumerate() {
                let mean = means[class(i as u32 / c as u32, y, i % c)];
                *o = gain(mean, v.into());
            }
        }
    }
    Ok(out)
}

/// The gain that brings `v` to `mean`, in 1/4096ths: 1 for a sample below [`GUARD`] of the
/// mean, and held at the largest a gain holds.
fn gain(mean: f64, v: u32) -> u16 {
    let v = f64::from(v);
    if v < GUARD * mean {
        return GAIN_ONE;
    }
    (mean / v * f64::from(GAIN_ONE))
        .round()
        .min(f64::from(u16::MAX)) as u16
}
