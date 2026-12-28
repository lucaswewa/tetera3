//! A frame read as the background is (ADR-0043, 16): binned by a whole number of pixels
//! each way, to about [`ACROSS`] across, each binned pixel its colours' mean counts.

use tetera_core::frame::{Channel, PixelFormat};
use tetera_core::{Error, PixelView, Result};

/// The width a frame is binned to, at least, where it is wider: the size microscope's
/// background detection analysed at.
pub(crate) const ACROSS: u32 = 320;

/// How a frame's samples are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// A Bayer mosaic: each site is one colour, as its pattern says.
    Mosaic,
    /// Interleaved colours, `samples` to a pixel, red, green and blue first.
    Interleaved {
        /// Samples to a pixel: 3, or 4 with an alpha left unread.
        samples: usize,
    },
    /// Grey, a sample a pixel.
    Grey,
}

fn reading(format: PixelFormat) -> Result<Reading> {
    match format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Bayer16 { .. } => Ok(Reading::Mosaic),
        PixelFormat::Rgb8 | PixelFormat::Rgb16 => Ok(Reading::Interleaved { samples: 3 }),
        PixelFormat::Rgba8 => Ok(Reading::Interleaved { samples: 4 }),
        PixelFormat::Mono8 | PixelFormat::Mono16 { .. } => Ok(Reading::Grey),
        other => Err(Error::invalid_argument(format!(
            "a background is measured in a camera's own counts: a Bayer mosaic, RGB or grey, \
             not {other:?}"
        ))),
    }
}

/// Whether frames of `format` are grey: neither a Bayer mosaic nor RGB. A format that
/// isn't a camera's, such as floats, is neither, and [`binning`] refuses it.
pub(crate) fn is_monochrome(format: PixelFormat) -> bool {
    matches!(reading(format), Ok(Reading::Grey))
}

/// The binning of a frame `width` pixels across, in `format`: the most whole pixels that
/// leave at least [`ACROSS`] across, one at least; on a Bayer mosaic an even number, two at
/// least, so that each binned pixel holds each of its colours. A format no camera gives
/// is refused.
pub(crate) fn binning(format: PixelFormat, width: u32) -> Result<u32> {
    let most = (width / ACROSS).max(1);
    Ok(match reading(format)? {
        Reading::Mosaic => (most - most % 2).max(2),
        Reading::Interleaved { .. } | Reading::Grey => most,
    })
}

/// A frame binned: each binned pixel's mean counts of red, green and blue, by rows, its
/// three alike for a grey frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Binned {
    /// Binned pixels across.
    pub width: usize,
    /// Binned pixels down.
    pub height: usize,
    /// Each binned pixel's means, by rows.
    pub values: Vec<[f64; 3]>,
    /// The samples read at full scale.
    pub clipped: u64,
    /// The samples read, alpha left out.
    pub samples: u64,
    /// Full scale, in counts: the format's significant bits'.
    pub full_scale: f64,
}

/// `frame`, binned `bin` pixels each way. Pixels left over at the right and the bottom
/// are left out.
pub(crate) fn read(frame: &dyn PixelView, bin: u32) -> Result<Binned> {
    let layout = *frame.layout();
    let format = layout.format;
    let how = reading(format)?;
    let bits = format
        .significant_bits()
        .ok_or_else(|| Error::invalid_argument(format!("{format:?} has no counts")))?;
    let full = (1u32 << bits) - 1;
    let pattern = format.bayer_pattern();
    if bin == 0 || (how == Reading::Mosaic && !bin.is_multiple_of(2)) {
        return Err(Error::invalid_argument(format!(
            "a {format:?} frame can't be binned {bin} pixels each way"
        )));
    }
    let size = bin as usize;
    let (width, height) = (layout.width as usize / size, layout.height as usize / size);
    let mut values = Vec::with_capacity(width * height);
    let (mut clipped, mut samples) = (0u64, 0u64);
    let mut sums = vec![[0u64; 3]; width];
    let mut counts = vec![[0u32; 3]; width];
    let mut row: Vec<u16> = Vec::with_capacity(layout.width as usize * 4);
    for by in 0..height {
        sums.fill([0; 3]);
        counts.fill([0; 3]);
        for y in (by * size)..((by + 1) * size) {
            let y = y as u32;
            row.clear();
            if format.bytes_per_sample() == 2 {
                row.extend(frame.samples_u16(y));
            } else {
                row.extend(frame.row(0, y).iter().map(|&b| u16::from(b)));
            }
            for x in 0..width * size {
                let (sum, count) = (&mut sums[x / size], &mut counts[x / size]);
                let mut add = |channel: usize, sample: u16| {
                    sum[channel] += u64::from(sample);
                    count[channel] += 1;
                    samples += 1;
                    if u32::from(sample) >= full {
                        clipped += 1;
                    }
                };
                match how {
                    Reading::Mosaic => {
                        let channel = match pattern.map(|p| p.channel_at(x as u32, y)) {
                            Some(Channel::Red) => 0,
                            Some(Channel::Blue) => 2,
                            _ => 1,
                        };
                        add(channel, row[x]);
                    }
                    Reading::Interleaved { samples: n } => {
                        for (channel, &sample) in row[x * n..x * n + 3].iter().enumerate() {
                            add(channel, sample);
                        }
                    }
                    Reading::Grey => add(0, row[x]),
                }
            }
        }
        for (sum, count) in sums.iter().zip(&counts) {
            let mean = |c: usize| sum[c] as f64 / f64::from(count[c].max(1));
            values.push(match how {
                Reading::Grey => [mean(0); 3],
                _ => [mean(0), mean(1), mean(2)],
            });
        }
    }
    Ok(Binned {
        width,
        height,
        values,
        clipped,
        samples,
        full_scale: f64::from(full),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tetera_core::frame::{BayerPattern, FrameLayout, FramePool, HostAllocator};
    use tetera_core::{Frame, PixelFormat};

    /// A `width` × `height` frame of `format`, each sample `sample(x, y, s)`, `s` its place
    /// within the pixel.
    pub(crate) fn frame(
        format: PixelFormat,
        width: u32,
        height: u32,
        sample: impl Fn(u32, u32, usize) -> u16,
    ) -> Frame {
        let layout = FrameLayout::new(format, width, height).unwrap();
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        let per = format.samples_per_pixel();
        let wide = format.bytes_per_sample() == 2;
        let stride = layout.stride;
        let data = frame.data_mut();
        for y in 0..height {
            for x in 0..width {
                for s in 0..per {
                    let value = sample(x, y, s);
                    let i = y as usize * stride + (x as usize * per + s) * if wide { 2 } else { 1 };
                    if wide {
                        data[i..i + 2].copy_from_slice(&value.to_le_bytes());
                    } else {
                        data[i] = u8::try_from(value).unwrap();
                    }
                }
            }
        }
        frame.freeze()
    }

    pub(crate) fn rggb12() -> PixelFormat {
        PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap()
    }

    #[test]
    fn a_mosaic_is_binned_by_an_even_number_two_at_least() {
        let bayer = rggb12();
        assert_eq!(binning(bayer, 1600).unwrap(), 4, "5 down to even");
        assert_eq!(binning(bayer, 640).unwrap(), 2);
        assert_eq!(binning(bayer, 400).unwrap(), 2, "two at least");
        assert_eq!(binning(PixelFormat::Mono8, 2592).unwrap(), 8);
        assert_eq!(binning(PixelFormat::Mono8, 320).unwrap(), 1);
        assert_eq!(binning(PixelFormat::Rgb8, 1000).unwrap(), 3);
        let floats = PixelFormat::PlanarF32 { planes: 3 };
        assert!(binning(floats, 640).is_err());
        assert!(!is_monochrome(floats) && !is_monochrome(bayer));
        assert!(is_monochrome(PixelFormat::Mono16 {
            significant_bits: 12
        }));
    }

    #[test]
    fn each_binned_pixel_of_a_mosaic_is_its_colours_means() {
        // Red 1000, the greens 2000 and 2200, blue 3000, on each 2 × 2 tile.
        let frame = frame(rggb12(), 10, 6, |x, y, _| match (x % 2, y % 2) {
            (0, 0) => 1000,
            (1, 0) => 2000,
            (0, 1) => 2200,
            _ => 3000,
        });
        let binned = read(&frame, 4).unwrap();
        assert_eq!((binned.width, binned.height), (2, 1), "the rest left out");
        assert_eq!(binned.values, vec![[1000.0, 2100.0, 3000.0]; 2]);
        assert_eq!((binned.clipped, binned.samples), (0, 32));
        assert_eq!(binned.full_scale, 4095.0);
        assert!(read(&frame, 3).is_err(), "odd on a mosaic");
    }

    #[test]
    fn grey_and_rgb_frames_are_binned_too_and_clipping_is_counted() {
        let grey = frame(
            PixelFormat::Mono8,
            4,
            4,
            |x, _, _| if x < 2 { 255 } else { 100 },
        );
        let binned = read(&grey, 2).unwrap();
        assert_eq!(
            binned.values,
            vec![[255.0; 3], [100.0; 3], [255.0; 3], [100.0; 3]]
        );
        assert_eq!((binned.clipped, binned.samples), (8, 16));
        let rgba = frame(PixelFormat::Rgba8, 2, 2, |_, _, s| [10, 20, 30, 255][s]);
        let binned = read(&rgba, 1).unwrap();
        assert_eq!(binned.values, vec![[10.0, 20.0, 30.0]; 4]);
        assert_eq!(binned.clipped, 0, "alpha isn't read");
        let rgb16 = frame(PixelFormat::Rgb16, 2, 2, |x, _, s| {
            (x as u16 + 1) * 100 * (s as u16 + 1)
        });
        let binned = read(&rgb16, 2).unwrap();
        assert_eq!(binned.values, vec![[150.0, 300.0, 450.0]]);
        assert_eq!(binned.full_scale, 65_535.0);
    }
}
