//! One grey plane of an image, binned: what registration and the sharpness measures read
//! (ADR-0040). A grey image gives its values as they are; a Bayer mosaic its green, each
//! 2 × 2 tile's two greens' mean; an RGB image its colours weighed, their luminance for
//! registration and their green for sharpness. Binning by `k` makes each value the mean of
//! `k × k` of those, the blocks left over at the right and the bottom left out.
//!
//! A frame is read row by row in place, its bytes as its format has them, without a copy;
//! the crate's views are read the same way. Each value is summed in `f64` from samples read
//! exactly as floats, so a plane is the same whichever of them it came from.

use crate::image::{Image, ImageRef, Integer, Sample, channels_text};
use crate::mosaic::MosaicRef;
use rayon::prelude::*;
use tetera_core::frame::{BayerPattern, Channel, PixelFormat, PixelView};
use tetera_core::{Error, Result};

/// What an RGB image's colours become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Colour {
    /// Their luminance, by Rec. 601's weights, as microscope's registration took it.
    Luminance,
    /// The green alone, as a mosaic's.
    Green,
}

impl Colour {
    /// Each channel's weight, red, green, blue and alpha.
    fn weights(self) -> [f32; 4] {
        match self {
            Self::Luminance => [0.299, 0.587, 0.114, 0.0],
            Self::Green => [0.0, 1.0, 0.0, 0.0],
        }
    }
}

/// What an image's samples are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// A Bayer mosaic: one site a pixel, its first tile this pattern.
    Mosaic(BayerPattern),
    /// Pixels of 1, 3 or 4 interleaved channels: grey, RGB or RGBA.
    Pixels(u8),
}

/// Reads row `y`'s samples into the slice it is given, as floats, each pixel's channels
/// interleaved.
type Read<'a> = dyn Fn(u32, &mut [f32]) + Send + Sync + 'a;

/// An image to reduce to one grey plane: a frame, or one of the crate's views.
pub(crate) struct Source<'a> {
    width: u32,
    height: u32,
    form: Form,
    read: Box<Read<'a>>,
}

impl std::fmt::Debug for Source<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.describe())
    }
}

impl<'a> Source<'a> {
    /// `frame`, read as its format says: a Bayer mosaic, grey, RGB or RGBA, in bytes or
    /// 16-bit words, or planes of floats, one for grey or three or four for colour.
    pub(crate) fn of_frame<F: PixelView + Sync>(frame: &'a F) -> Result<Self> {
        let layout = *frame.layout();
        let (width, height) = (layout.width, layout.height);
        let source = |form, read: Box<Read<'a>>| Source {
            width,
            height,
            form,
            read,
        };
        Ok(match layout.format {
            PixelFormat::Bayer8 { pattern } => source(
                Form::Mosaic(pattern),
                Box::new(move |y, out| bytes(frame, y, out)),
            ),
            PixelFormat::Bayer16 { pattern, .. } => source(
                Form::Mosaic(pattern),
                Box::new(move |y, out| words(frame, y, out)),
            ),
            PixelFormat::Mono8 | PixelFormat::Rgb8 | PixelFormat::Rgba8 => {
                let channels = layout.format.samples_per_pixel() as u8;
                source(
                    Form::Pixels(channels),
                    Box::new(move |y, out| bytes(frame, y, out)),
                )
            }
            PixelFormat::Mono16 { .. } | PixelFormat::Rgb16 => {
                let channels = layout.format.samples_per_pixel() as u8;
                source(
                    Form::Pixels(channels),
                    Box::new(move |y, out| words(frame, y, out)),
                )
            }
            PixelFormat::PlanarF32 { planes } if matches!(planes, 1 | 3 | 4) => source(
                Form::Pixels(planes),
                Box::new(move |y, out| floats(frame, planes, y, out)),
            ),
            other => {
                return Err(Error::invalid_argument(format!(
                    "a {other:?} frame: grey, RGB or RGBA, a Bayer mosaic, or one, three or \
                     four planes of floats"
                )));
            }
        })
    }

    /// `mosaic`'s sites.
    pub(crate) fn of_mosaic<S: Integer>(mosaic: MosaicRef<'a, S>) -> Self {
        let layout = *mosaic.layout();
        Source {
            width: layout.width,
            height: layout.height,
            form: Form::Mosaic(layout.pattern),
            read: Box::new(move |y, out| {
                for (o, &s) in out.iter_mut().zip(mosaic.row(y)) {
                    *o = s.to_f32();
                }
            }),
        }
    }

    /// `image`'s pixels: grey, RGB or RGBA.
    pub(crate) fn of_image<T: Sample>(image: ImageRef<'a, T>) -> Result<Self> {
        let channels = image.channels();
        if !matches!(channels, 1 | 3 | 4) {
            return Err(Error::invalid_argument(format!(
                "an image of {}: grey, RGB or RGBA",
                channels_text(channels)
            )));
        }
        Ok(Source {
            width: image.width(),
            height: image.height(),
            form: Form::Pixels(channels),
            read: Box::new(move |y, out| {
                for (o, &s) in out.iter_mut().zip(image.row(y)) {
                    *o = s.to_f32();
                }
            }),
        })
    }

    /// How many of its pixels across, and down, each of its plane's values stands for before
    /// binning: 2 for a mosaic's green, each a tile, and 1 otherwise.
    pub(crate) fn scale(&self) -> u32 {
        match self.form {
            Form::Mosaic(_) => 2,
            Form::Pixels(_) => 1,
        }
    }

    /// Its plane's size unbinned: a mosaic's whole tiles, or its pixels.
    pub(crate) fn plane_size(&self) -> (u32, u32) {
        let s = self.scale();
        (self.width / s, self.height / s)
    }

    /// What it is, for messages: "a 1600 × 1200 mosaic", "a 640 × 480 image of 3 channels".
    pub(crate) fn describe(&self) -> String {
        match self.form {
            Form::Mosaic(_) => format!("a {} × {} mosaic", self.width, self.height),
            Form::Pixels(c) => format!(
                "a {} × {} image of {}",
                self.width,
                self.height,
                channels_text(c)
            ),
        }
    }

    /// Whether `other` is an image of the same shape: its size, and a mosaic or the same
    /// channels.
    pub(crate) fn is_like(&self, other: &Source<'_>) -> bool {
        let shape = |s: &Source<'_>| {
            let form = match s.form {
                Form::Mosaic(_) => 0,
                Form::Pixels(c) => c,
            };
            (s.width, s.height, form)
        };
        shape(self) == shape(other)
    }

    /// Its grey plane, its colours as `colour` says, binned by `bin`, 1 or more: each value
    /// the mean of a `bin × bin` block of the plane's unbinned values, the part blocks at the
    /// right and the bottom left out. An error if no whole block is left.
    pub(crate) fn plane(&self, colour: Colour, bin: u32) -> Result<Image<f32>> {
        let (pw, ph) = self.plane_size();
        let bin = bin.max(1);
        let (width, height) = (pw / bin, ph / bin);
        if width == 0 || height == 0 {
            return Err(Error::invalid_argument(format!(
                "{}, binned by {bin}, leaves no plane",
                self.describe()
            )));
        }
        let mut plane = Image::zeroed(width, height, 1)?;
        let row_len = self.width as usize
            * match self.form {
                Form::Mosaic(_) => 1,
                Form::Pixels(c) => usize::from(c),
            };
        let scale = self.scale();
        let block = f64::from(bin * bin)
            * match self.form {
                Form::Mosaic(_) => 2.0,
                Form::Pixels(_) => 1.0,
            };
        plane.view_mut().par_rows().for_each_init(
            || (vec![0f32; row_len], vec![0f64; width as usize]),
            |(samples, sums), (j, out)| {
                sums.fill(0.0);
                // The image's rows this row of the plane takes: `bin` of its values' rows.
                let first = j * bin * scale;
                for y in first..first + bin * scale {
                    (self.read)(y, samples);
                    self.add_row(y, samples, colour, bin, sums);
                }
                for (o, s) in out.iter_mut().zip(sums.iter()) {
                    *o = (*s / block) as f32;
                }
            },
        );
        Ok(plane)
    }

    /// Adds row `y`'s part of each block to `sums`: a mosaic's greens on it, or its pixels'
    /// channels weighed.
    fn add_row(&self, y: u32, samples: &[f32], colour: Colour, bin: u32, sums: &mut [f64]) {
        let bin = bin as usize;
        match self.form {
            Form::Mosaic(pattern) => {
                // The row's green is the first or the second site of each tile.
                let g = usize::from(!is_green(pattern.channel_at(0, y)));
                for (b, sum) in sums.iter_mut().enumerate() {
                    let tiles = &samples[2 * b * bin..2 * (b + 1) * bin];
                    *sum += tiles
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|tile| f64::from(tile[g]))
                        .sum::<f64>();
                }
            }
            Form::Pixels(1) => {
                for (b, sum) in sums.iter_mut().enumerate() {
                    *sum += samples[b * bin..(b + 1) * bin]
                        .iter()
                        .map(|&v| f64::from(v))
                        .sum::<f64>();
                }
            }
            Form::Pixels(c) => {
                let c = usize::from(c);
                let weights = colour.weights();
                for (b, sum) in sums.iter_mut().enumerate() {
                    *sum += samples[b * bin * c..(b + 1) * bin * c]
                        .chunks_exact(c)
                        .map(|pixel| {
                            pixel
                                .iter()
                                .zip(weights)
                                .map(|(&v, w)| f64::from(v) * f64::from(w))
                                .sum::<f64>()
                        })
                        .sum::<f64>();
                }
            }
        }
    }
}

/// Whether a site of `channel` is green.
fn is_green(channel: Channel) -> bool {
    matches!(channel, Channel::GreenOnRed | Channel::GreenOnBlue)
}

/// Row `y` of a frame of bytes, read into `out`.
fn bytes(frame: &impl PixelView, y: u32, out: &mut [f32]) {
    for (o, &b) in out.iter_mut().zip(frame.row(0, y)) {
        *o = f32::from(b);
    }
}

/// Row `y` of a frame of little-endian 16-bit words, read into `out`.
fn words(frame: &impl PixelView, y: u32, out: &mut [f32]) {
    let (words, _) = frame.row(0, y).as_chunks::<2>();
    for (o, &w) in out.iter_mut().zip(words) {
        *o = f32::from(u16::from_le_bytes(w));
    }
}

/// Row `y` of a frame of `planes` planes of little-endian floats, read into `out` with each
/// pixel's planes interleaved.
fn floats(frame: &impl PixelView, planes: u8, y: u32, out: &mut [f32]) {
    let planes = usize::from(planes);
    for p in 0..planes {
        let (values, _) = frame.row(p, y).as_chunks::<4>();
        for (o, &v) in out.iter_mut().skip(p).step_by(planes).zip(values) {
            *o = f32::from_le_bytes(v);
        }
    }
}
