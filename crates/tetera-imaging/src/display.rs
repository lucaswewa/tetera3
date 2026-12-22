//! The display transform: samples of up to 16 bits to the 8 a person sees, channel by
//! channel. Each channel has black and white levels, below and above which it is black and
//! white; between them, a tone curve. And [`Stretch`], which picks the levels from the
//! image's histograms, so that faint and bright specimens both fill the range.
//!
//! **For a kernel:** a transform is a lookup table of 65,536 entries per channel
//! ([`TABLE_SIZE`]), made once on the host in `f64`. Output sample `c` of a pixel is
//! `tables[c × 65,536 + v]`, `v` being its input sample, a byte or a word. A kernel that
//! looks values up in the same tables matches this to the bit.

use crate::image::{Image, ImageMut, ImageRef, Integer, MAX_CHANNELS};
use crate::stats::Histograms;
use rayon::prelude::*;
use tetera_core::{Error, Result};

/// Entries in each channel's table: one for every 16-bit value.
pub const TABLE_SIZE: usize = 1 << 16;

/// A tone curve, from 0..=1 to 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    /// As it is.
    Linear,
    /// `t^(1/γ)`, for γ above 0.
    Gamma(f64),
    /// The sRGB transfer function (IEC 61966-2-1): linear near black, then a power of 1/2.4.
    Srgb,
}

impl Curve {
    /// The curve at `t`, from 0 to 1.
    pub fn apply(self, t: f64) -> f64 {
        match self {
            Self::Linear => t,
            Self::Gamma(gamma) => t.powf(1.0 / gamma),
            Self::Srgb if t <= 0.003_130_8 => 12.92 * t,
            Self::Srgb => 1.055 * t.powf(1.0 / 2.4) - 0.055,
        }
    }
}

/// A channel's black and white levels: at or below `black` it is 0, at or above `white` 255.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Levels {
    /// The darkest value shown as black.
    pub black: u16,
    /// The brightest value shown as white.
    pub white: u16,
}

impl Levels {
    /// The full range of values to `full_scale`: 0 is black and `full_scale` white.
    pub fn full(full_scale: u16) -> Self {
        Self {
            black: 0,
            white: full_scale.max(1),
        }
    }
}

/// A display transform: a table for each channel.
#[derive(Clone, PartialEq, Eq)]
pub struct DisplayTransform {
    channels: u8,
    tables: Vec<u8>,
}

impl DisplayTransform {
    /// A transform with `levels` for each channel, in order, and one `curve`.
    pub fn new(levels: &[Levels], curve: Curve) -> Result<Self> {
        if levels.is_empty() || levels.len() > usize::from(MAX_CHANNELS) {
            return Err(Error::invalid_argument(format!(
                "a display transform takes 1 to {MAX_CHANNELS} channels' levels, not {}",
                levels.len()
            )));
        }
        if let Curve::Gamma(gamma) = curve
            && !(gamma.is_finite() && gamma > 0.0)
        {
            return Err(Error::invalid_argument(format!(
                "a gamma must be above 0, not {gamma}"
            )));
        }
        let mut tables = Vec::with_capacity(levels.len() * TABLE_SIZE);
        for (channel, level) in levels.iter().enumerate() {
            if level.white <= level.black {
                return Err(Error::invalid_argument(format!(
                    "channel {channel}'s white, {}, must be above its black, {}",
                    level.white, level.black
                )));
            }
            let span = f64::from(level.white - level.black);
            tables.extend((0..TABLE_SIZE).map(|v| {
                let t = ((v as f64 - f64::from(level.black)) / span).clamp(0.0, 1.0);
                (curve.apply(t) * 255.0).round().clamp(0.0, 255.0) as u8
            }));
        }
        Ok(Self {
            channels: levels.len() as u8,
            tables,
        })
    }

    /// One `level` for each of `channels`.
    pub fn uniform(channels: u8, level: Levels, curve: Curve) -> Result<Self> {
        Self::new(&vec![level; usize::from(channels)], curve)
    }

    /// Channels it transforms.
    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// Its tables, [`TABLE_SIZE`] entries a channel, one channel after another.
    pub fn tables(&self) -> &[u8] {
        &self.tables
    }

    fn check(&self, channels: u8) -> Result<()> {
        if channels != self.channels {
            return Err(Error::invalid_argument(format!(
                "a display transform of {} channels can't take an image of {channels}",
                self.channels
            )));
        }
        Ok(())
    }
}

impl std::fmt::Debug for DisplayTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DisplayTransform({} channels)", self.channels)
    }
}

/// `image` through `transform`: each sample looked up in its channel's table.
pub fn display<T: Integer>(
    image: ImageRef<'_, T>,
    transform: &DisplayTransform,
) -> Result<Image<u8>> {
    transform.check(image.channels())?;
    let mut out = Image::zeroed(image.width(), image.height(), image.channels())?;
    display_into(image, transform, out.view_mut())?;
    Ok(out)
}

/// `image` through `transform` into `out`, of `image`'s size and channels.
pub fn display_into<T: Integer>(
    image: ImageRef<'_, T>,
    transform: &DisplayTransform,
    mut out: ImageMut<'_, u8>,
) -> Result<()> {
    transform.check(image.channels())?;
    out.expect(
        "the display transform",
        image.width(),
        image.height(),
        image.channels(),
    )?;
    let c = usize::from(image.channels());
    let tables: Vec<&[u8]> = transform.tables.chunks(TABLE_SIZE).collect();
    out.par_rows().for_each(|(y, row)| {
        for (o, pixel) in row.chunks_mut(c).zip(image.row(y).chunks(c)) {
            for ((o, &v), table) in o.iter_mut().zip(pixel).zip(&tables) {
                let v: u32 = v.into();
                *o = table[v as usize];
            }
        }
    });
    Ok(())
}

/// An automatic stretch: the levels that leave a small share of the samples black and of
/// them white, from the image's histograms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// The share of samples shown black, 0 to 1: 0 makes the darkest sample black.
    pub black_clip: f64,
    /// The share shown white, 0 to 1: 0 makes the brightest sample white.
    pub white_clip: f64,
    /// Whether every channel takes the same levels, from their histograms together, which
    /// keeps their balance; or each its own, which balances them.
    pub linked: bool,
}

impl Default for Stretch {
    /// A tenth of a percent black and white, the channels linked.
    fn default() -> Self {
        Self {
            black_clip: 0.001,
            white_clip: 0.001,
            linked: true,
        }
    }
}

impl Stretch {
    /// The levels for each of `histograms`' channels: black at the start of the bin where
    /// more than `black_clip` of the samples lie at or below it, and white at the end of the
    /// bin where more than `white_clip` lie at or above it; so no more than those shares are
    /// clipped. Levels that would meet are opened a value either side. Empty histograms give
    /// the full range.
    pub fn levels(&self, histograms: &Histograms) -> Result<Vec<Levels>> {
        for (what, clip) in [("black", self.black_clip), ("white", self.white_clip)] {
            if !(0.0..1.0).contains(&clip) {
                return Err(Error::invalid_argument(format!(
                    "a stretch's {what} clip is a share of at least 0 and below 1, not {clip}"
                )));
            }
        }
        let channels = histograms.channels();
        if self.linked {
            let levels = self.of(histograms, &histograms.merged());
            return Ok(vec![levels; channels]);
        }
        Ok(histograms
            .all()
            .iter()
            .map(|counts| self.of(histograms, counts))
            .collect())
    }

    /// The levels of one histogram's `counts`.
    fn of(&self, histograms: &Histograms, counts: &[u64]) -> Levels {
        let full = histograms.full_scale();
        let total: u64 = counts.iter().sum();
        if total == 0 {
            return Levels::full(full);
        }
        // More than `clip` of `total`, a whole number: below `total` for a clip below 1.
        let past = |clip: f64| (clip * total as f64).floor() as u64 + 1;
        let bins = counts.iter().enumerate();
        let black = *histograms
            .values_of(passing(bins.clone(), past(self.black_clip)))
            .start();
        let white = *histograms
            .values_of(passing(bins.rev(), past(self.white_clip)))
            .end();
        if white > black {
            return Levels { black, white };
        }
        // One value, or clips that crossed: open the levels around it.
        let around = black.min(white);
        let (black, white) = (around.saturating_sub(1), around.saturating_add(1).min(full));
        if white > black {
            Levels { black, white }
        } else {
            Levels::full(full)
        }
    }

    /// The transform for `histograms`' channels, stretched, through `curve`.
    pub fn transform(&self, histograms: &Histograms, curve: Curve) -> Result<DisplayTransform> {
        DisplayTransform::new(&self.levels(histograms)?, curve)
    }
}

/// The first of `bins`, in their order, by which `need` samples have been counted.
fn passing<'a>(bins: impl Iterator<Item = (usize, &'a u64)>, need: u64) -> usize {
    let mut seen = 0;
    for (b, &n) in bins {
        seen += n;
        if seen >= need {
            return b;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TWELVE: Levels = Levels {
        black: 0,
        white: 4_095,
    };

    fn levels(black: u16, white: u16) -> Levels {
        Levels { black, white }
    }

    #[test]
    fn the_tables_ends_are_black_and_white_and_it_never_falls() {
        for curve in [
            Curve::Linear,
            Curve::Gamma(2.2),
            Curve::Gamma(0.5),
            Curve::Srgb,
        ] {
            let t = DisplayTransform::new(&[levels(100, 3_000)], curve).unwrap();
            let table = t.tables();
            assert_eq!(table.len(), TABLE_SIZE);
            assert!(
                table[..=100].iter().all(|&v| v == 0),
                "{curve:?}: black to 100"
            );
            assert!(
                table[3_000..].iter().all(|&v| v == 255),
                "{curve:?}: white from 3,000"
            );
            assert!(
                table[101] < 255 && table[2_999] > 0,
                "{curve:?}: between, between"
            );
            assert!(
                table.windows(2).all(|w| w[0] <= w[1]),
                "{curve:?} never falls"
            );
        }
    }

    #[test]
    fn the_curves_are_what_they_say() {
        let at = |curve, v: u16| {
            DisplayTransform::new(&[TWELVE], curve).unwrap().tables()[usize::from(v)]
        };
        // Halfway, 2,047.5 of 4,095 rounds to 2,048: linear 127.5 → 128; γ 2.2 → 186.
        assert_eq!(at(Curve::Linear, 2_048), 128);
        assert_eq!(
            at(Curve::Gamma(2.2), 2_048),
            (255.0 * (2_048.0f64 / 4_095.0).powf(1.0 / 2.2)).round() as u8
        );
        assert_eq!(at(Curve::Gamma(1.0), 1_000), at(Curve::Linear, 1_000));
        // sRGB: 0.18 grey shows as 118.
        assert_eq!(at(Curve::Srgb, (0.18f64 * 4_095.0).round() as u16), 118);
        // Near black, sRGB is linear, 12.92 times.
        assert_eq!(Curve::Srgb.apply(0.003), 12.92 * 0.003);
        // Where its pieces meet, the standard's constants leave a step of about 1e-5.
        assert!((Curve::Srgb.apply(0.003_130_8) - Curve::Srgb.apply(0.003_130_9)).abs() < 1e-4);
        assert!((Curve::Srgb.apply(1.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn each_channel_has_its_own_levels_and_bytes_look_up_as_words_do() {
        let t = DisplayTransform::new(
            &[levels(0, 1_000), levels(0, 2_000), levels(0, 4_000)],
            Curve::Linear,
        )
        .unwrap();
        let image = Image::new(2, 1, 3, vec![1_000u16, 1_000, 1_000, 500, 500, 500]).unwrap();
        let out = display(image.view(), &t).unwrap();
        assert_eq!(out.samples(), [255, 128, 64, 128, 64, 32]);
        assert_eq!((out.width(), out.height(), out.channels()), (2, 1, 3));
        assert_eq!(t.channels(), 3);
        assert_eq!(format!("{t:?}"), "DisplayTransform(3 channels)");
        let grey = DisplayTransform::uniform(1, levels(0, 255), Curve::Linear).unwrap();
        let bytes = Image::new(3, 1, 1, vec![0u8, 128, 255]).unwrap();
        assert_eq!(
            display(bytes.view(), &grey).unwrap().samples(),
            [0, 128, 255]
        );
        let words = bytes.map(u16::from);
        assert_eq!(
            display(words.view(), &grey).unwrap(),
            display(bytes.view(), &grey).unwrap()
        );
    }

    #[test]
    fn every_value_finds_its_own_channels_table_on_padded_rows() {
        let t = DisplayTransform::new(
            &[levels(0, 1_000), levels(500, 3_000), levels(0, 4_095)],
            Curve::Gamma(2.2),
        )
        .unwrap();
        let image = crate::pattern::test_pattern(100, 50, 12);
        let stride = 100 * 3 + 5;
        let mut samples = vec![0u16; stride * 50];
        for (y, row) in image.rows().enumerate() {
            samples[y * stride..y * stride + row.len()].copy_from_slice(row);
        }
        let padded = ImageRef::new(100, 50, 3, stride, &samples).unwrap();
        let mut out = vec![7u8; stride * 50];
        display_into(
            padded,
            &t,
            ImageMut::new(100, 50, 3, stride, &mut out).unwrap(),
        )
        .unwrap();
        for y in 0..50 {
            let row = &out[y * stride..(y + 1) * stride];
            for (i, (&o, &v)) in row.iter().zip(image.row(y as u32)).enumerate() {
                assert_eq!(
                    o,
                    t.tables()[(i % 3) * TABLE_SIZE + usize::from(v)],
                    "({i}, {y})"
                );
            }
            assert_eq!(row[300..], [7; 5], "the padding is left");
        }
    }

    #[test]
    fn bad_levels_curves_and_images_are_refused() {
        let err = DisplayTransform::new(&[levels(10, 10)], Curve::Linear).unwrap_err();
        assert_eq!(
            err.to_string(),
            "channel 0's white, 10, must be above its black, 10"
        );
        let err = DisplayTransform::new(&[], Curve::Linear).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a display transform takes 1 to 4 channels' levels, not 0"
        );
        assert!(DisplayTransform::new(&[TWELVE; 5], Curve::Linear).is_err());
        assert!(DisplayTransform::new(&[TWELVE; 4], Curve::Linear).is_ok());
        for gamma in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                DisplayTransform::new(&[TWELVE], Curve::Gamma(gamma)).is_err(),
                "{gamma}"
            );
        }
        let err = DisplayTransform::new(&[TWELVE], Curve::Gamma(0.0)).unwrap_err();
        assert_eq!(err.to_string(), "a gamma must be above 0, not 0");
        let t = DisplayTransform::uniform(3, TWELVE, Curve::Srgb).unwrap();
        let grey = Image::new(1, 1, 1, vec![0u16]).unwrap();
        let err = display(grey.view(), &t).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a display transform of 3 channels can't take an image of 1"
        );
        let rgb = Image::new(1, 1, 3, vec![0u16; 3]).unwrap();
        let mut small = Image::<u8>::zeroed(1, 2, 3).unwrap();
        let err = display_into(rgb.view(), &t, small.view_mut()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the display transform writes 1 × 1 of 3 channels, not 1 × 2 of 3 channels"
        );
        assert_eq!(Levels::full(4_095), TWELVE);
        assert_eq!(
            Levels::full(0),
            levels(0, 1),
            "a transform can still be made"
        );
    }

    /// Histograms of one channel holding `counts[v]` samples of each value `v`.
    fn histogram(full: u16, bins: usize, values: &[(u16, usize)]) -> Histograms {
        let samples: Vec<u16> = values.iter().flat_map(|&(v, n)| vec![v; n]).collect();
        let image = Image::new(samples.len() as u32, 1, 1, samples).unwrap();
        Histograms::of_image(image.view(), full, bins).unwrap()
    }

    #[test]
    fn a_stretch_clips_no_more_than_its_shares() {
        // 1,000 samples: 5 at 10, 990 from 100 to 1,089, and 5 at 4,000.
        let mut values: Vec<(u16, usize)> = (100..1_090).map(|v| (v, 1)).collect();
        values.extend([(10, 5), (4_000, 5)]);
        let h = histogram(4_095, 4_096, &values);
        let at = |black_clip, white_clip| {
            Stretch {
                black_clip,
                white_clip,
                linked: true,
            }
            .levels(&h)
            .unwrap()[0]
        };
        assert_eq!(
            at(0.0, 0.0),
            levels(10, 4_000),
            "the darkest and the brightest"
        );
        assert_eq!(
            at(0.0055, 0.0055),
            levels(100, 1_089),
            "the outliers clipped"
        );
        assert_eq!(at(0.0045, 0.0045), levels(10, 4_000), "not more than asked");
        assert_eq!(at(0.1055, 0.0), levels(200, 4_000), "5 + 100 of the 1,000");
        // Coarse bins give their first value for black and their last for white.
        let coarse = histogram(4_095, 16, &values);
        let l = Stretch {
            black_clip: 0.0055,
            white_clip: 0.0055,
            linked: true,
        }
        .levels(&coarse)
        .unwrap()[0];
        assert_eq!(
            l,
            levels(0, 1_279),
            "bins of 256: 100 is in 0 to 255, 1,089 in 1,024 to 1,279"
        );
        // The default clips a tenth of a percent.
        assert_eq!(Stretch::default().levels(&h).unwrap()[0], levels(10, 4_000));
    }

    #[test]
    fn a_flat_or_empty_image_stretches_to_something_showable() {
        let flat = histogram(4_095, 4_096, &[(1_000, 50)]);
        assert_eq!(
            Stretch::default().levels(&flat).unwrap()[0],
            levels(999, 1_001)
        );
        let black = histogram(4_095, 4_096, &[(0, 50)]);
        assert_eq!(Stretch::default().levels(&black).unwrap()[0], levels(0, 1));
        let white = histogram(4_095, 4_096, &[(4_095, 50)]);
        assert_eq!(
            Stretch::default().levels(&white).unwrap()[0],
            levels(4_094, 4_095)
        );
        let empty =
            Histograms::of_image(Image::<u16>::zeroed(0, 0, 2).unwrap().view(), 255, 256).unwrap();
        assert_eq!(
            Stretch::default().levels(&empty).unwrap(),
            [levels(0, 255); 2]
        );
        let t = Stretch::default().transform(&flat, Curve::Linear).unwrap();
        assert_eq!(t.tables()[1_000], 128, "mid-grey");
        for clip in [-0.1, 1.0, f64::NAN] {
            let bad = Stretch {
                black_clip: clip,
                ..Stretch::default()
            };
            assert!(bad.levels(&flat).is_err(), "{clip}");
        }
        let err = Stretch {
            white_clip: 2.0,
            ..Stretch::default()
        }
        .levels(&flat)
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "a stretch's white clip is a share of at least 0 and below 1, not 2"
        );
    }

    #[test]
    fn linked_channels_share_their_levels_and_unlinked_ones_balance() {
        // Red to 1,000, green to 2,000, blue to 4,000.
        let image = Image::from_fn(1_000, 1, 3, |x, _, c| {
            (x as u16 + 1) * [1, 2, 4][usize::from(c)]
        })
        .unwrap();
        let h = Histograms::of_image(image.view(), 4_095, 4_096).unwrap();
        let tight = |linked| {
            Stretch {
                black_clip: 0.0,
                white_clip: 0.0,
                linked,
            }
            .levels(&h)
            .unwrap()
        };
        assert_eq!(tight(true), [levels(1, 4_000); 3]);
        assert_eq!(
            tight(false),
            [levels(1, 1_000), levels(2, 2_000), levels(4, 4_000)]
        );
        let balanced = Stretch {
            black_clip: 0.0,
            white_clip: 0.0,
            linked: false,
        }
        .transform(&h, Curve::Linear)
        .unwrap();
        let out = display(image.view(), &balanced).unwrap();
        assert_eq!(
            out.pixel(999, 0),
            Some(&[255u8, 255, 255][..]),
            "each channel's brightest, white"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn a_stretch_never_clips_more_than_it_may(
            values in proptest::collection::vec(0u16..4_096, 1..400),
            black_clip in 0.0f64..0.5, white_clip in 0.0f64..0.5, bins in 1usize..4_097,
        ) {
            let n = values.len() as f64;
            let image = Image::new(values.len() as u32, 1, 1, values.clone()).unwrap();
            let h = Histograms::of_image(image.view(), 4_095, bins).unwrap();
            let l = Stretch { black_clip, white_clip, linked: true }.levels(&h).unwrap()[0];
            prop_assert!(l.white > l.black);
            if values.iter().any(|&v| v != values[0]) {
                let below = values.iter().filter(|&&v| v < l.black).count() as f64;
                let above = values.iter().filter(|&&v| v > l.white).count() as f64;
                prop_assert!(below <= black_clip * n, "{} below {}", below, l.black);
                prop_assert!(above <= white_clip * n, "{} above {}", above, l.white);
            }
        }

        #[test]
        fn any_levels_and_curve_give_a_table_from_black_to_white_that_never_falls(
            black in 0u16..60_000, span in 1u16..5_000, curve in 0usize..4, gamma in 0.2f64..5.0,
        ) {
            let white = black + span;
            let curve = [Curve::Linear, Curve::Gamma(gamma), Curve::Srgb, Curve::Gamma(1.0 / gamma)]
                [curve];
            let t = DisplayTransform::new(&[levels(black, white)], curve).unwrap();
            let table = t.tables();
            prop_assert!(table[..=usize::from(black)].iter().all(|&v| v == 0), "black to {}", black);
            prop_assert!(table[usize::from(white)..].iter().all(|&v| v == 255), "white from {}", white);
            prop_assert!(table.windows(2).all(|w| w[0] <= w[1]), "{:?} never falls", curve);
        }
    }
}
