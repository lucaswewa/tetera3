//! Statistics of a mosaic or an image: a histogram for each colour or channel, the
//! saturation mask at a preview's size, and line profiles along a row and down a column.
//!
//! - **Histograms** split `0..=full_scale` into even bins: value `v` falls in bin
//!   `min(v, full_scale) × bins / (full_scale + 1)`, in integers, which fits 32 bits. A
//!   mosaic's are red's, green's and blue's, its two greens in one; an image's are its
//!   channels'.
//! - **The saturation mask** has a cell for each pixel of a preview: pixel (`x`, `y`) of a
//!   `w × h` image falls in cell `(x × mw / w, y × mh / h)` of an `mw × mh` mask, which is
//!   255 where a pixel in it has a sample at or above the full scale, and 0 elsewhere. A
//!   mosaic's sites are an image of one channel.
//! - **Line profiles** give each channel's values along a row or down a column; a mosaic's,
//!   a value for each 2 × 2 tile along it: red, the mean of the greens, and blue.

use crate::image::{Image, ImageMut, ImageRef, Integer};
use crate::mosaic::{MosaicRef, colour};
use rayon::prelude::*;
use std::ops::RangeInclusive;
use tetera_core::{Error, Result};

/// Histograms of a mosaic's colours or an image's channels, their bins evenly from 0 to the
/// full scale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histograms {
    full_scale: u16,
    bins: usize,
    counts: Vec<Vec<u64>>,
}

impl Histograms {
    /// Empty histograms of `channels`, in `bins` bins up to `full_scale`, checked: 1 to
    /// `full_scale + 1` bins.
    fn empty(channels: usize, full_scale: u16, bins: usize) -> Result<Self> {
        let most = usize::from(full_scale) + 1;
        if !(1..=most).contains(&bins) {
            return Err(Error::invalid_argument(format!(
                "a histogram of values to {full_scale} has 1 to {most} bins, not {bins}"
            )));
        }
        Ok(Self {
            full_scale,
            bins,
            counts: vec![vec![0; bins]; channels],
        })
    }

    /// The histograms of a mosaic's red, green and blue sites, the two greens in one, in
    /// `bins` bins up to its full scale.
    pub fn of_mosaic<S: Integer>(mosaic: MosaicRef<'_, S>, bins: usize) -> Result<Self> {
        let layout = *mosaic.layout();
        let empty = Self::empty(3, layout.max(), bins)?;
        let sum = (0..layout.height)
            .into_par_iter()
            .fold(
                || empty.clone(),
                |mut h, y| {
                    let colours = [0, 1].map(|x| colour(layout.channel_at(x, y)));
                    for (x, &v) in mosaic.row(y).iter().enumerate() {
                        let b = h.bin_of(v.into());
                        h.counts[colours[x & 1]][b] += 1;
                    }
                    h
                },
            )
            .reduce(|| empty.clone(), Self::add);
        Ok(sum)
    }

    /// The histograms of each of an image's channels, in `bins` bins up to `full_scale`.
    /// Samples above the full scale count in the last bin.
    pub fn of_image<T: Integer>(
        image: ImageRef<'_, T>,
        full_scale: u16,
        bins: usize,
    ) -> Result<Self> {
        let c = usize::from(image.channels());
        let empty = Self::empty(c, full_scale, bins)?;
        let sum = (0..image.height())
            .into_par_iter()
            .fold(
                || empty.clone(),
                |mut h, y| {
                    for pixel in image.row(y).chunks(c) {
                        for (channel, &v) in pixel.iter().enumerate() {
                            let b = h.bin_of(v.into());
                            h.counts[channel][b] += 1;
                        }
                    }
                    h
                },
            )
            .reduce(|| empty.clone(), Self::add);
        Ok(sum)
    }

    fn add(mut self, other: Self) -> Self {
        for (a, b) in self.counts.iter_mut().zip(&other.counts) {
            for (x, y) in a.iter_mut().zip(b) {
                *x += y;
            }
        }
        self
    }

    /// The largest value: the bins split `0..=full_scale`.
    pub fn full_scale(&self) -> u16 {
        self.full_scale
    }

    /// Bins in each histogram.
    pub fn bins(&self) -> usize {
        self.bins
    }

    /// Histograms: a mosaic's three colours, or an image's channels.
    pub fn channels(&self) -> usize {
        self.counts.len()
    }

    /// Channel `channel`'s counts, bin by bin; empty beyond the channels.
    pub fn counts(&self, channel: usize) -> &[u64] {
        self.counts.get(channel).map_or(&[], Vec::as_slice)
    }

    /// Each channel's counts.
    pub fn all(&self) -> &[Vec<u64>] {
        &self.counts
    }

    /// Every channel's counts added, bin by bin.
    pub fn merged(&self) -> Vec<u64> {
        let mut sum = vec![0; self.bins];
        for counts in &self.counts {
            for (s, &c) in sum.iter_mut().zip(counts) {
                *s += c;
            }
        }
        sum
    }

    /// The samples counted in one channel.
    pub fn total(&self, channel: usize) -> u64 {
        self.counts(channel).iter().sum()
    }

    /// The bin `value` falls in.
    pub fn bin_of(&self, value: u32) -> usize {
        let full = u64::from(self.full_scale);
        (u64::from(value).min(full) * self.bins as u64 / (full + 1)) as usize
    }

    /// The values bin `bin` holds, the last bin's to the full scale.
    pub fn values_of(&self, bin: usize) -> RangeInclusive<u16> {
        let (scale, bins) = (u64::from(self.full_scale) + 1, self.bins as u64);
        let first = |b: u64| (b * scale).div_ceil(bins);
        let b = (bin as u64).min(bins - 1);
        first(b) as u16..=(first(b + 1) - 1) as u16
    }
}

/// A saturation mask, and how many pixels were saturated.
#[derive(Debug, Clone, PartialEq)]
pub struct Saturation {
    /// The mask: 255 where a pixel in the cell is saturated, 0 elsewhere.
    pub mask: Image<u8>,
    /// Pixels with a sample at or above the full scale.
    pub saturated: u64,
    /// Pixels in all.
    pub pixels: u64,
}

impl Saturation {
    /// The share of pixels saturated, 0 to 1; 0 of none.
    pub fn share(&self) -> f64 {
        if self.pixels == 0 {
            0.0
        } else {
            self.saturated as f64 / self.pixels as f64
        }
    }
}

/// `image`'s saturation mask of `size` cells across and down, for samples at or above
/// `full_scale`. For a mosaic, its sites and its full scale.
pub fn saturation<T: Integer>(
    image: ImageRef<'_, T>,
    full_scale: u16,
    size: (u32, u32),
) -> Result<Saturation> {
    let mut mask = Image::zeroed(size.0, size.1, 1)?;
    let saturated = saturation_into(image, full_scale, mask.view_mut())?;
    Ok(Saturation {
        mask,
        saturated,
        pixels: u64::from(image.width()) * u64::from(image.height()),
    })
}

/// `image`'s saturation mask written to `mask`, one channel of any size but empty: the
/// pixels saturated.
pub fn saturation_into<T: Integer>(
    image: ImageRef<'_, T>,
    full_scale: u16,
    mut mask: ImageMut<'_, u8>,
) -> Result<u64> {
    let (mw, mh) = (mask.width(), mask.height());
    if mask.channels() != 1 || mw == 0 || mh == 0 {
        return Err(Error::invalid_argument(format!(
            "a saturation mask is one channel of at least 1 × 1, not {mw} × {mh} of {}",
            mask.channels()
        )));
    }
    let (w, h) = (u64::from(image.width()), u64::from(image.height()));
    let c = usize::from(image.channels());
    let full = u32::from(full_scale);
    let saturated = mask
        .par_rows()
        .map(|(my, cells)| {
            cells.fill(0);
            // The rows whose cells are in this row of the mask: y × mh / h = my.
            let first = |m: u64| (m * h).div_ceil(u64::from(mh)) as u32;
            let mut count = 0;
            for y in first(u64::from(my))..first(u64::from(my) + 1) {
                for (x, pixel) in image.row(y).chunks(c).enumerate() {
                    if pixel.iter().any(|&v| v.into() >= full) {
                        count += 1;
                        cells[(x as u64 * u64::from(mw) / w) as usize] = 255;
                    }
                }
            }
            count
        })
        .sum();
    Ok(saturated)
}

/// A line through an image: a row, or a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Line {
    /// Along row `y`.
    Row(u32),
    /// Down column `x`.
    Column(u32),
}

/// A line profile: each channel's values along a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// The line, as it was taken: one beyond the image is its last row or column.
    pub line: Line,
    /// Each channel's values along it, from the left or the top.
    pub values: Vec<Vec<f32>>,
}

/// The line within `width × height`: one beyond is the last.
fn within(line: Line, width: u32, height: u32) -> Line {
    match line {
        Line::Row(y) => Line::Row(y.min(height.saturating_sub(1))),
        Line::Column(x) => Line::Column(x.min(width.saturating_sub(1))),
    }
}

/// `image`'s profile along `line`: each channel's samples, exactly.
pub fn profile<T: Integer>(image: ImageRef<'_, T>, line: Line) -> Profile {
    let line = within(line, image.width(), image.height());
    let c = usize::from(image.channels());
    let mut values = vec![Vec::new(); c];
    let mut take = |pixel: &[T]| {
        for (v, &s) in values.iter_mut().zip(pixel) {
            v.push(s.to_f32());
        }
    };
    match line {
        Line::Row(y) => image.row(y).chunks(c).for_each(&mut take),
        Line::Column(x) => (0..image.height())
            .filter_map(|y| image.pixel(x, y))
            .for_each(take),
    }
    Profile { line, values }
}

/// `mosaic`'s profile along `line`, a value for each 2 × 2 tile it passes through: red, the
/// mean of the greens, and blue. An odd last row or column has no tiles, and passes through
/// the tiles above or left of it.
pub fn mosaic_profile<S: Integer>(mosaic: MosaicRef<'_, S>, line: Line) -> Profile {
    let layout = *mosaic.layout();
    let line = within(line, layout.width, layout.height);
    let (tw, th) = (layout.width / 2, layout.height / 2);
    let tile = |tx: u32, ty: u32| -> [f32; 3] {
        let mut sum = [0u32; 3];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, y) = (2 * tx + dx, 2 * ty + dy);
            let v: u32 = mosaic.site(x, y).map_or(0, Into::into);
            sum[colour(layout.channel_at(x, y))] += v;
        }
        // Exact: the sums are integers below 2^18, and the greens' halved.
        [sum[0] as f32, sum[1] as f32 / 2.0, sum[2] as f32]
    };
    let tiles: Vec<[f32; 3]> = match line {
        Line::Row(_) if th == 0 => Vec::new(),
        Line::Column(_) if tw == 0 => Vec::new(),
        Line::Row(y) => (0..tw).map(|tx| tile(tx, (y / 2).min(th - 1))).collect(),
        Line::Column(x) => (0..th).map(|ty| tile((x / 2).min(tw - 1), ty)).collect(),
    };
    let values = (0..3)
        .map(|c| tiles.iter().map(|t| t[c]).collect())
        .collect();
    Profile { line, values }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mosaic::{Mosaic, MosaicLayout};
    use proptest::prelude::*;
    use tetera_core::frame::{BayerPattern, Channel};

    fn mosaic(
        width: u32,
        height: u32,
        bits: u8,
        pattern: BayerPattern,
        f: impl Fn(u32, u32) -> u16,
    ) -> Mosaic {
        let layout = MosaicLayout {
            width,
            height,
            pattern,
            significant_bits: bits,
        };
        let sites = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        Mosaic::new(layout, sites.map(|(x, y)| f(x, y)).collect()).unwrap()
    }

    #[test]
    fn the_bins_split_the_full_scale_evenly() {
        // Three bins over 8 bits, each 256 / 3 values wide.
        for (v, b) in [(85, 0), (86, 1), (170, 1), (171, 2), (255, 2)] {
            let m = mosaic(4, 4, 8, BayerPattern::Rggb, |_, _| v);
            let h = Histograms::of_mosaic(m.view(), 3).unwrap();
            assert_eq!(h.counts(1)[b], 8, "{v} in bin {b}");
            assert_eq!((h.total(0), h.total(1), h.total(2)), (4, 8, 4));
        }
        let h =
            Histograms::of_mosaic(mosaic(4, 4, 8, BayerPattern::Rggb, |_, _| 0).view(), 3).unwrap();
        assert_eq!(
            [0, 1, 2].map(|b| h.values_of(b)),
            [0..=85, 86..=170, 171..=255]
        );
        assert_eq!(h.values_of(9), 171..=255, "beyond the last, the last");
        assert_eq!((h.full_scale(), h.bins(), h.channels()), (255, 3, 3));
        assert_eq!(h.bin_of(1_000), 2, "above the full scale, the last");
        assert!(h.counts(3).is_empty());
        let err = Histograms::of_mosaic(mosaic(2, 2, 8, BayerPattern::Rggb, |_, _| 0).view(), 257)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "a histogram of values to 255 has 1 to 256 bins, not 257"
        );
        assert!(
            Histograms::of_mosaic(mosaic(2, 2, 8, BayerPattern::Rggb, |_, _| 0).view(), 0).is_err()
        );
    }

    #[test]
    fn every_bins_values_fall_in_it_and_no_others() {
        for (full, bins) in [
            (255u16, 256),
            (255, 7),
            (4_095, 256),
            (4_095, 4_096),
            (65_535, 1_000),
            (1, 2),
            (1, 1),
        ] {
            let h = Histograms::empty(1, full, bins).unwrap();
            let mut next = 0u32;
            for b in 0..bins {
                let values = h.values_of(b);
                assert_eq!(
                    u32::from(*values.start()),
                    next,
                    "{full}, {bins}: bin {b} starts"
                );
                for v in [*values.start(), *values.end()] {
                    assert_eq!(h.bin_of(v.into()), b, "{full}, {bins}: {v}");
                }
                next = u32::from(*values.end()) + 1;
            }
            assert_eq!(
                next,
                u32::from(full) + 1,
                "{full}, {bins}: to the full scale"
            );
        }
    }

    #[test]
    fn a_mosaics_histograms_are_its_colours_and_an_images_its_channels() {
        let colours = |c: Channel| [100, 200, 300, 400][crate::bayer::plane_index(c)];
        for pattern in [
            BayerPattern::Rggb,
            BayerPattern::Gbrg,
            BayerPattern::Bggr,
            BayerPattern::Grbg,
        ] {
            let m = mosaic(6, 4, 12, pattern, |x, y| colours(pattern.channel_at(x, y)));
            let h = Histograms::of_mosaic(m.view(), 4_096).unwrap();
            assert_eq!((h.counts(0)[100], h.counts(2)[400]), (6, 6), "{pattern:?}");
            assert_eq!(
                (h.counts(1)[200], h.counts(1)[300]),
                (6, 6),
                "{pattern:?}: both greens"
            );
            assert_eq!(h.merged().iter().sum::<u64>(), 24);
        }
        let image = Image::new(2, 2, 3, vec![1u8, 2, 3, 1, 2, 4, 1, 5, 3, 0, 2, 3]).unwrap();
        let h = Histograms::of_image(image.view(), 255, 256).unwrap();
        assert_eq!(h.channels(), 3);
        assert_eq!((h.counts(0)[1], h.counts(0)[0]), (3, 1));
        assert_eq!((h.counts(1)[2], h.counts(1)[5]), (3, 1));
        assert_eq!((h.counts(2)[3], h.counts(2)[4]), (3, 1));
        let words = Image::new(3, 1, 1, vec![0u16, 4_095, 60_000]).unwrap();
        let h = Histograms::of_image(words.view(), 4_095, 2).unwrap();
        assert_eq!(h.counts(0), [1, 2], "above the full scale, the last bin");
    }

    #[test]
    fn histograms_match_a_count_site_by_site_on_padded_rows() {
        let hash = |x: u32, y: u32| {
            ((x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 4_096) as u16
        };
        let m = mosaic(37, 23, 12, BayerPattern::Gbrg, hash);
        let stride = 40;
        let mut sites = vec![4_095u16; stride * 23];
        for (y, row) in m.sites().rows().enumerate() {
            sites[y * stride..y * stride + 37].copy_from_slice(row);
        }
        let padded = MosaicRef::new(*m.layout(), stride, &sites).unwrap();
        for bins in [1, 64, 256, 4_096] {
            let h = Histograms::of_mosaic(padded, bins).unwrap();
            let mut expected = vec![vec![0u64; bins]; 3];
            for y in 0..23 {
                for x in 0..37 {
                    let v = u64::from(hash(x, y));
                    let c = colour(BayerPattern::Gbrg.channel_at(x, y));
                    expected[c][(v * bins as u64 / 4_096) as usize] += 1;
                }
            }
            assert_eq!(h.all(), expected, "{bins} bins");
        }
    }

    #[test]
    fn the_mask_marks_the_cells_with_a_saturated_pixel() {
        // 8 × 6 of 12 bits into a 4 × 3 mask: each cell 2 × 2 sites.
        let m = mosaic(8, 6, 12, BayerPattern::Rggb, |x, y| match (x, y) {
            (0, 0) | (5, 3) | (7, 5) => 4_095,
            (6, 0) => 4_094,
            _ => 100,
        });
        let s = saturation(m.view().sites(), m.layout().max(), (4, 3)).unwrap();
        assert_eq!(s.mask.samples(), [255, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255]);
        assert_eq!((s.saturated, s.pixels), (3, 48));
        assert_eq!(s.share(), 3.0 / 48.0);
        // A mask larger than the image: the cells a pixel falls in.
        let big = saturation(m.view().sites(), 4_095, (16, 12)).unwrap();
        assert_eq!(big.saturated, 3);
        assert_eq!(big.mask.samples().iter().filter(|&&v| v == 255).count(), 3);
        assert_eq!(big.mask.pixel(10, 6), Some(&[255u8][..]));
        // An image is saturated where any channel is.
        let rgb = Image::new(2, 1, 3, vec![10u16, 4_095, 10, 10, 10, 10]).unwrap();
        let s = saturation(rgb.view(), 4_095, (2, 1)).unwrap();
        assert_eq!((s.mask.samples(), s.saturated), (&[255u8, 0][..], 1));
        let none = saturation(Image::<u8>::zeroed(0, 0, 1).unwrap().view(), 255, (3, 2)).unwrap();
        assert_eq!((none.saturated, none.share()), (0, 0.0));
        assert!(none.mask.samples().iter().all(|&v| v == 0));
        let err = saturation(rgb.view(), 4_095, (0, 3)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a saturation mask is one channel of at least 1 × 1, not 0 × 3 of 1"
        );
    }

    #[test]
    fn a_mask_is_cleared_before_it_is_marked() {
        let rgb = Image::new(2, 2, 1, vec![0u8, 255, 0, 0]).unwrap();
        let mut samples = vec![9u8; 2 * 4];
        let mask = ImageMut::new(2, 2, 1, 4, &mut samples).unwrap();
        assert_eq!(saturation_into(rgb.view(), 255, mask).unwrap(), 1);
        assert_eq!(samples, [0, 255, 9, 9, 0, 0, 9, 9], "the padding left");
    }

    #[test]
    fn profiles_run_along_rows_and_down_columns_and_stop_at_the_edge() {
        let image =
            Image::from_fn(4, 3, 2, |x, y, c| (100 * y + 10 * x) as u16 + u16::from(c)).unwrap();
        let row = profile(image.view(), Line::Row(1));
        assert_eq!(
            row.values,
            [
                vec![100.0, 110.0, 120.0, 130.0],
                vec![101.0, 111.0, 121.0, 131.0]
            ]
        );
        let column = profile(image.view(), Line::Column(9));
        assert_eq!(column.line, Line::Column(3), "beyond the image, its last");
        assert_eq!(column.values[0], [30.0, 130.0, 230.0]);
        let empty = profile(Image::<u8>::zeroed(0, 0, 1).unwrap().view(), Line::Row(4));
        assert_eq!(
            (empty.line, empty.values),
            (Line::Row(0), vec![Vec::<f32>::new()])
        );
    }

    #[test]
    fn a_mosaics_profile_gives_each_tiles_colours() {
        // 6 × 4 RGGB, numbered: tile (1, 0) holds 2, 3 / 8, 9: red 2, greens 3 and 8, blue 9.
        let m = mosaic(6, 4, 16, BayerPattern::Rggb, |x, y| (6 * y + x) as u16);
        let row = mosaic_profile(m.view(), Line::Row(1));
        assert_eq!(
            row.values,
            [
                vec![0.0, 2.0, 4.0],
                vec![3.5, 5.5, 7.5],
                vec![7.0, 9.0, 11.0]
            ]
        );
        let column = mosaic_profile(m.view(), Line::Column(3));
        assert_eq!(
            column.values,
            [vec![2.0, 14.0], vec![5.5, 17.5], vec![9.0, 21.0]]
        );
        // An odd last row has no tiles of its own: it runs through those above it.
        let odd = mosaic(6, 5, 16, BayerPattern::Rggb, |x, y| (6 * y + x) as u16);
        let last = mosaic_profile(odd.view(), Line::Row(99));
        assert_eq!(last.line, Line::Row(4));
        assert_eq!(last.values[0], [12.0, 14.0, 16.0]);
        let thin = mosaic(1, 5, 16, BayerPattern::Rggb, |_, _| 7);
        assert!(
            mosaic_profile(thin.view(), Line::Column(0))
                .values
                .iter()
                .all(Vec::is_empty)
        );
        assert!(
            mosaic_profile(thin.view(), Line::Row(0))
                .values
                .iter()
                .all(Vec::is_empty)
        );
        // Every pattern gives each colour its own.
        for pattern in [BayerPattern::Grbg, BayerPattern::Gbrg, BayerPattern::Bggr] {
            let m = mosaic(4, 4, 12, pattern, |x, y| {
                [100, 200, 300, 400][crate::bayer::plane_index(pattern.channel_at(x, y))]
            });
            let p = mosaic_profile(m.view(), Line::Row(2));
            assert_eq!(
                p.values,
                [vec![100.0; 2], vec![250.0; 2], vec![400.0; 2]],
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn the_sim_cameras_default_frame() {
        // 1,600 × 1,200 sites of 12 bits into a 256-bin histogram and a 320 × 240 mask.
        let m = mosaic(1_600, 1_200, 12, BayerPattern::Rggb, |x, y| {
            if x >= 1_590 && y < 10 {
                4_095
            } else {
                ((x + y) % 4_000) as u16
            }
        });
        let h = Histograms::of_mosaic(m.view(), 256).unwrap();
        assert_eq!(h.merged().iter().sum::<u64>(), 1_600 * 1_200);
        assert_eq!(h.total(1), 1_600 * 1_200 / 2);
        let s = saturation(m.view().sites(), 4_095, (320, 240)).unwrap();
        assert_eq!(s.saturated, 100);
        let marked: Vec<(u32, u32)> = (0..240)
            .flat_map(|y| (0..320).map(move |x| (x, y)))
            .filter(|&(x, y)| s.mask.pixel(x, y) == Some(&[255][..]))
            .collect();
        assert_eq!(marked, [(318, 0), (319, 0), (318, 1), (319, 1)]);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn histograms_count_every_sample_once_and_the_mask_marks_where_they_saturate(
            w in 1u32..30, h in 1u32..20, channels in 1u8..=4, bins in 1usize..300,
            mw in 1u32..40, mh in 1u32..30, seed in any::<u64>(),
        ) {
            let mut state = seed | 1;
            let image = Image::from_fn(w, h, channels, |_, _, _| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % 300) as u8
            }).unwrap();
            let hist = Histograms::of_image(image.view(), 255, bins.min(256)).unwrap();
            for c in 0..usize::from(channels) {
                prop_assert_eq!(hist.total(c), u64::from(w) * u64::from(h));
            }
            let s = saturation(image.view(), 250, (mw, mh)).unwrap();
            let mut expected = vec![0u8; (mw * mh) as usize];
            let mut count = 0;
            for y in 0..h {
                for x in 0..w {
                    if image.pixel(x, y).unwrap().iter().any(|&v| v >= 250) {
                        count += 1;
                        expected[((y * mh / h) * mw + x * mw / w) as usize] = 255;
                    }
                }
            }
            prop_assert_eq!(s.saturated, count);
            prop_assert_eq!(s.mask.samples(), &expected[..]);
        }

        #[test]
        fn a_profile_is_its_line_and_a_mosaics_its_superpixels(
            w in 1u32..20, h in 1u32..16, channels in 1u8..=4, at in 0u32..40, seed in any::<u16>(),
        ) {
            let image = Image::from_fn(w, h, channels, |x, y, c| {
                (x * 31 + y * 17 + u32::from(c)) as u16 ^ seed
            })
            .unwrap();
            let (y, x) = (at.min(h - 1), at.min(w - 1));
            let row = profile(image.view(), Line::Row(at));
            let column = profile(image.view(), Line::Column(at));
            prop_assert_eq!((row.line, column.line), (Line::Row(y), Line::Column(x)));
            for c in 0..usize::from(channels) {
                let along: Vec<f32> =
                    (0..w).map(|x| f32::from(image.pixel(x, y).unwrap()[c])).collect();
                let down: Vec<f32> =
                    (0..h).map(|y| f32::from(image.pixel(x, y).unwrap()[c])).collect();
                prop_assert_eq!(&row.values[c], &along);
                prop_assert_eq!(&column.values[c], &down);
            }
            // A mosaic's profile is its superpixel's row, the greens' mean unrounded. Sites
            // hashed from where they are, so a tile's greens may sum to an odd number.
            let m = mosaic(2 * w, 2 * h, 16, BayerPattern::Gbrg, |x, y| {
                (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).rotate_left(11) as u16
                    ^ seed
            });
            let tiles = crate::bayer::superpixel(m.view());
            let planes = crate::bayer::split(m.view());
            let p = mosaic_profile(m.view(), Line::Row(2 * at + 1));
            for tx in 0..w {
                let (s, t) = (tiles.pixel(tx, y).unwrap(), tx as usize);
                let green = |c| f32::from(planes.plane(c).pixel(tx, y).unwrap()[0]);
                let mean = (green(Channel::GreenOnRed) + green(Channel::GreenOnBlue)) / 2.0;
                prop_assert_eq!(p.values[0][t], f32::from(s[0]));
                prop_assert_eq!(p.values[1][t], mean);
                prop_assert_eq!((p.values[1][t] + 0.5).floor(), f32::from(s[1]));
                prop_assert_eq!(p.values[2][t], f32::from(s[2]));
            }
        }
    }
}
