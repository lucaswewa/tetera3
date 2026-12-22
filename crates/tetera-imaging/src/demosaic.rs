//! Demosaicing: a Bayer mosaic to interleaved RGB, by bilinear interpolation, or by Malvar,
//! He and Cutler's gradient-corrected linear interpolation ("High-quality linear
//! interpolation for demosaicing of Bayer-patterned color images", ICASSP 2004).
//!
//! Both are linear filters whose weights, over a common power of two, are whole numbers:
//! quarters for bilinear, sixteenths for Malvar–He–Cutler, whose paper gives eighths and
//! halves of them. So each value is an integer sum. Beyond the edges the mosaic is mirrored
//! without repeating the edge ([`mirror`]), which keeps every site's colour.
//!
//! **For a kernel:** each output sample is the sum, in 32-bit integers, of `weight × site`
//! over its filter's taps ([`Demosaic::filters`]), each site `dx` columns and `dy` rows from
//! the one being made and mirrored at the edges; then, with `shift` the method's
//! [`Demosaic::shift`] and `max` the mosaic's full scale:
//!
//! - into `u8` or `u16`, `min((max(sum, 0) + 2^(shift − 1)) >> shift, max)`: rounded halves
//!   up and clamped to the mosaic's range;
//! - into `f32`, `sum / 2^shift`, exact, as `|sum|` is below 2^24, and neither rounded nor
//!   clamped, so it keeps the filter's overshoot.
//!
//! A kernel that does the same sums, in any order, matches this to the bit.

use crate::image::{Image, ImageMut, Integer, Sample};
use crate::mosaic::{MosaicLayout, MosaicRef, mirror};
use rayon::prelude::*;
use tetera_core::frame::Channel;
use tetera_core::{Error, Result};

/// How to demosaic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Demosaic {
    /// Bilinear: each missing colour the mean of its nearest sites of that colour.
    Bilinear,
    /// Malvar, He and Cutler's: bilinear, corrected by the second difference of the site's
    /// own colour.
    MalvarHeCutler,
}

/// A tap of a filter: the site `dx` columns and `dy` rows from the one being made, and its
/// weight, as `(dx, dy, weight)`.
pub type Tap = (i32, i32, i32);

/// The site itself, in quarters and in sixteenths.
const SELF_4: &[Tap] = &[(0, 0, 4)];
const SELF_16: &[Tap] = &[(0, 0, 16)];

/// Bilinear, in quarters: the four nearest across and down, the four diagonal, or the two in
/// the row or in the column.
const CROSS: &[Tap] = &[(-1, 0, 1), (1, 0, 1), (0, -1, 1), (0, 1, 1)];
const DIAGONAL: &[Tap] = &[(-1, -1, 1), (1, -1, 1), (-1, 1, 1), (1, 1, 1)];
const ROW: &[Tap] = &[(-1, 0, 2), (1, 0, 2)];
const COLUMN: &[Tap] = &[(0, -1, 2), (0, 1, 2)];

/// Malvar–He–Cutler's filters, in sixteenths: green at red or blue; red or blue at the
/// other; red or blue at green from the row's neighbours, and from the column's.
const GREEN_AT_RB: &[Tap] = &[
    (0, 0, 8),
    (-1, 0, 4),
    (1, 0, 4),
    (0, -1, 4),
    (0, 1, 4),
    (-2, 0, -2),
    (2, 0, -2),
    (0, -2, -2),
    (0, 2, -2),
];
const RB_AT_BR: &[Tap] = &[
    (0, 0, 12),
    (-1, -1, 4),
    (1, -1, 4),
    (-1, 1, 4),
    (1, 1, 4),
    (-2, 0, -3),
    (2, 0, -3),
    (0, -2, -3),
    (0, 2, -3),
];
const RB_AT_G_ROW: &[Tap] = &[
    (0, 0, 10),
    (-1, 0, 8),
    (1, 0, 8),
    (-2, 0, -2),
    (2, 0, -2),
    (-1, -1, -2),
    (1, -1, -2),
    (-1, 1, -2),
    (1, 1, -2),
    (0, -2, 1),
    (0, 2, 1),
];
const RB_AT_G_COLUMN: &[Tap] = &[
    (0, 0, 10),
    (0, -1, 8),
    (0, 1, 8),
    (0, -2, -2),
    (0, 2, -2),
    (-1, -1, -2),
    (1, -1, -2),
    (-1, 1, -2),
    (1, 1, -2),
    (-2, 0, 1),
    (2, 0, 1),
];

impl Demosaic {
    /// Both methods.
    pub const ALL: [Self; 2] = [Self::Bilinear, Self::MalvarHeCutler];

    /// How far its filters reach from the site they make, across or down: 1 or 2 sites.
    pub fn reach(self) -> u32 {
        match self {
            Self::Bilinear => 1,
            Self::MalvarHeCutler => 2,
        }
    }

    /// The smallest mosaic it takes, across and down: one more than its reach, so that every
    /// site its filters read, mirrored, is inside.
    pub fn min_size(self) -> u32 {
        self.reach() + 1
    }

    /// The power of two its weights are over: 2 for quarters, 4 for sixteenths.
    pub fn shift(self) -> u32 {
        match self {
            Self::Bilinear => 2,
            Self::MalvarHeCutler => 4,
        }
    }

    /// Its filters for red, green and blue at a site of `channel`. Each one's weights sum to
    /// `2^shift`, and each makes the site's own colour from the site alone.
    pub fn filters(self, channel: Channel) -> [&'static [Tap]; 3] {
        match (self, channel) {
            (Self::Bilinear, Channel::Red) => [SELF_4, CROSS, DIAGONAL],
            (Self::Bilinear, Channel::Blue) => [DIAGONAL, CROSS, SELF_4],
            (Self::Bilinear, Channel::GreenOnRed) => [ROW, SELF_4, COLUMN],
            (Self::Bilinear, Channel::GreenOnBlue) => [COLUMN, SELF_4, ROW],
            (Self::MalvarHeCutler, Channel::Red) => [SELF_16, GREEN_AT_RB, RB_AT_BR],
            (Self::MalvarHeCutler, Channel::Blue) => [RB_AT_BR, GREEN_AT_RB, SELF_16],
            (Self::MalvarHeCutler, Channel::GreenOnRed) => [RB_AT_G_ROW, SELF_16, RB_AT_G_COLUMN],
            (Self::MalvarHeCutler, Channel::GreenOnBlue) => [RB_AT_G_COLUMN, SELF_16, RB_AT_G_ROW],
        }
    }
}

/// Checks `method` can demosaic a mosaic of `layout` into samples of `T`.
fn check<T: Sample>(layout: &MosaicLayout, method: Demosaic) -> Result<()> {
    let min = method.min_size();
    if layout.width < min || layout.height < min {
        return Err(Error::invalid_argument(format!(
            "{method:?} needs a mosaic of at least {min} × {min}, not {} × {}",
            layout.width, layout.height
        )));
    }
    if !T::holds(layout.max()) {
        return Err(Error::invalid_argument(format!(
            "a mosaic of {} bits doesn't fit {} samples: demosaic it to u16 or f32",
            layout.significant_bits,
            T::NAME
        )));
    }
    Ok(())
}

/// `mosaic` demosaiced by `method` to interleaved RGB of its size, in its own scale: a
/// 12-bit mosaic gives values to 4,095. Into `u8` only for a mosaic of 8 bits or fewer.
pub fn demosaic<S: Integer, T: Sample>(
    mosaic: MosaicRef<'_, S>,
    method: Demosaic,
) -> Result<Image<T>> {
    let layout = *mosaic.layout();
    check::<T>(&layout, method)?;
    let mut image = Image::zeroed(layout.width, layout.height, 3)?;
    demosaic_into(mosaic, method, image.view_mut())?;
    Ok(image)
}

/// `mosaic` demosaiced by `method` into `out`, an RGB image of its size.
pub fn demosaic_into<S: Integer, T: Sample>(
    mosaic: MosaicRef<'_, S>,
    method: Demosaic,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    let layout = *mosaic.layout();
    check::<T>(&layout, method)?;
    out.expect("demosaicing", layout.width, layout.height, 3)?;
    out.par_rows()
        .for_each(|(y, row)| demosaic_row(mosaic, method, y, row));
    Ok(())
}

/// Row `y` of the result: for each pixel, its filters' sums over the rows within reach.
fn demosaic_row<S: Integer, T: Sample>(
    mosaic: MosaicRef<'_, S>,
    method: Demosaic,
    y: u32,
    out: &mut [T],
) {
    let layout = *mosaic.layout();
    let (w, h) = (layout.width as i32, layout.height as i32);
    let reach = method.reach() as i32;
    let (shift, max) = (method.shift(), layout.max());
    // Rows y − 2 to y + 2, mirrored; those beyond the method's reach, which its filters
    // never read, stand in for the nearest within it.
    let rows: [&[S]; 5] = std::array::from_fn(|k| {
        let dy = (k as i32 - 2).clamp(-reach, reach);
        mosaic.row(mirror(y as i32 + dy, h) as u32)
    });
    let filters = [
        method.filters(layout.channel_at(0, y)),
        method.filters(layout.channel_at(1, y)),
    ];
    for (x, pixel) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = x as i32;
        // Columns are mirrored only within reach of an edge.
        let inside = x >= reach && x < w - reach;
        for (value, taps) in pixel.iter_mut().zip(filters[(x & 1) as usize]) {
            let mut sum = 0i32;
            for &(dx, dy, weight) in taps {
                let column = if inside { x + dx } else { mirror(x + dx, w) };
                let site: u32 = rows[(dy + 2) as usize][column as usize].into();
                sum += weight * site as i32;
            }
            *value = T::from_sum(sum, shift, max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bayer::mosaic;
    use crate::mosaic::{Mosaic, colour};
    use crate::pattern::{psnr, test_pattern};
    use proptest::prelude::*;
    use tetera_core::Rect;
    use tetera_core::frame::BayerPattern;

    const PATTERNS: [BayerPattern; 4] = [
        BayerPattern::Rggb,
        BayerPattern::Grbg,
        BayerPattern::Gbrg,
        BayerPattern::Bggr,
    ];
    const CHANNELS: [Channel; 4] = [
        Channel::Red,
        Channel::GreenOnRed,
        Channel::GreenOnBlue,
        Channel::Blue,
    ];

    fn flat(width: u32, height: u32, rgb: [u16; 3]) -> Image<u16> {
        Image::new(
            width,
            height,
            3,
            rgb.repeat(width as usize * height as usize),
        )
        .unwrap()
    }

    fn layout(width: u32, height: u32, pattern: BayerPattern) -> MosaicLayout {
        MosaicLayout {
            width,
            height,
            pattern,
            significant_bits: 12,
        }
    }

    #[test]
    fn every_filter_weighs_to_its_denominator_and_takes_its_own_site_whole() {
        for method in Demosaic::ALL {
            for channel in CHANNELS {
                let rgb = method.filters(channel);
                for (k, taps) in rgb.iter().enumerate() {
                    let total: i32 = taps.iter().map(|t| t.2).sum();
                    assert_eq!(total, 1 << method.shift(), "{method:?} at {channel:?}, {k}");
                    let reach = method.reach() as i32;
                    assert!(
                        taps.iter()
                            .all(|&(dx, dy, _)| dx.abs() <= reach && dy.abs() <= reach)
                    );
                }
                assert_eq!(
                    rgb[colour(channel)],
                    [(0, 0, 1 << method.shift())],
                    "{method:?} at {channel:?}: the site's own colour is the site"
                );
            }
        }
        assert_eq!(Demosaic::Bilinear.min_size(), 2);
        assert_eq!(Demosaic::MalvarHeCutler.min_size(), 3);
    }

    #[test]
    fn the_filters_read_only_sites_of_the_colour_they_make() {
        // Away from the site itself, a filter for a colour reads that colour's sites, or, for
        // Malvar–He–Cutler's correction, the site's own colour: either green, at a green site.
        for method in Demosaic::ALL {
            for pattern in PATTERNS {
                for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
                    let channel = pattern.channel_at(x, y);
                    for (k, taps) in method.filters(channel).iter().enumerate() {
                        for &(dx, dy, _) in taps.iter().filter(|t| (t.0, t.1) != (0, 0)) {
                            let read =
                                pattern.channel_at((x as i32 + dx) as u32, (y as i32 + dy) as u32);
                            assert!(
                                colour(read) == k || colour(read) == colour(channel),
                                "{method:?} {pattern:?} at ({x}, {y}) makes {k} from {read:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn flat_colours_survive_mosaicing_and_demosaicing_exactly_to_the_edges() {
        for pattern in PATTERNS {
            for method in Demosaic::ALL {
                for (width, height) in [(3, 3), (4, 5), (9, 6)] {
                    let rgb = flat(width, height, [1_000, 2_500, 4_000]);
                    let m = mosaic(rgb.view(), pattern, 12).unwrap();
                    let out: Image<u16> = demosaic(m.view(), method).unwrap();
                    assert_eq!(out, rgb, "{method:?} {pattern:?} {width} × {height}");
                    let floats: Image<f32> = demosaic(m.view(), method).unwrap();
                    assert_eq!(floats, rgb.map(f32::from));
                }
            }
        }
    }

    #[test]
    fn a_bright_site_among_dark_ones_gives_the_filters_weights() {
        // Away from the edges, a single red site of 4,000 among zeros gives each filter's
        // weight on it: Malvar–He–Cutler's green two sites away is pulled below zero, and
        // bilinear's isn't.
        let mut sites = vec![0u16; 81];
        sites[4 * 9 + 4] = 4_000;
        let m = Mosaic::new(layout(9, 9, BayerPattern::Rggb), sites).unwrap();
        let floats: Image<f32> = demosaic(m.view(), Demosaic::MalvarHeCutler).unwrap();
        // At the red site: itself; green 8/16 of it; blue 12/16 of it, as its diagonals are 0.
        assert_eq!(floats.pixel(4, 4), Some(&[4_000.0, 2_000.0, 3_000.0][..]));
        assert_eq!(floats.pixel(2, 4).unwrap()[1], -500.0, "−2/16 of it");
        assert_eq!(
            floats.pixel(5, 4).unwrap()[0],
            2_000.0,
            "8/16 of it, from the row"
        );
        assert_eq!(
            floats.pixel(4, 3).unwrap()[0],
            2_000.0,
            "8/16, from the column"
        );
        assert_eq!(
            floats.pixel(5, 5).unwrap()[0],
            1_000.0,
            "4/16, from the diagonal"
        );
        assert_eq!(
            floats.pixel(6, 4).unwrap()[0],
            0.0,
            "another red site is itself"
        );
        let clamped: Image<u16> = demosaic(m.view(), Demosaic::MalvarHeCutler).unwrap();
        assert_eq!(clamped.pixel(2, 4).unwrap()[1], 0);
        let bilinear: Image<f32> = demosaic(m.view(), Demosaic::Bilinear).unwrap();
        assert_eq!(bilinear.pixel(4, 4), Some(&[4_000.0, 0.0, 0.0][..]));
        assert_eq!(
            bilinear.pixel(5, 4),
            Some(&[2_000.0, 0.0, 0.0][..]),
            "the mean of its row's reds"
        );
        assert_eq!(
            bilinear.pixel(5, 5).unwrap()[0],
            1_000.0,
            "a quarter, from the diagonal"
        );
    }

    #[test]
    fn the_edges_mirror_without_repeating() {
        // 3 × 3 RGGB, numbered: green at (0, 1) and its red from the column, sites (0, 0)
        // and (0, 2), which bilinear averages; at (0, 0) the red's blue is the diagonal
        // (1, 1), mirrored to itself four times.
        let m = Mosaic::new(layout(3, 3, BayerPattern::Rggb), (10..19u16).collect()).unwrap();
        let out: Image<u16> = demosaic(m.view(), Demosaic::Bilinear).unwrap();
        // 10 11 12 / 13 14 15 / 16 17 18
        assert_eq!(out.pixel(0, 1), Some(&[13u16, 13, 14][..]));
        assert_eq!(out.pixel(0, 0), Some(&[10u16, 12, 14][..]));
        assert_eq!(out.pixel(1, 0), Some(&[11u16, 11, 14][..]));
        assert_eq!(out.pixel(2, 2), Some(&[18u16, 16, 14][..]));
    }

    #[test]
    fn a_crop_at_an_odd_offset_demosaics_like_the_whole_frame() {
        let rgb = test_pattern(40, 30, 12);
        for pattern in PATTERNS {
            let whole = mosaic(rgb.view(), pattern, 12).unwrap();
            for method in Demosaic::ALL {
                let full: Image<u16> = demosaic(whole.view(), method).unwrap();
                for (cx, cy) in [(1, 0), (0, 1), (3, 5), (8, 8)] {
                    let roi = Rect::new(cx, cy, 20, 16);
                    let cropped: Image<u16> =
                        demosaic(whole.view().crop(roi).unwrap(), method).unwrap();
                    // Away from the crop's own edges, which it mirrors, the two agree.
                    for y in 2..14 {
                        for x in 2..18 {
                            assert_eq!(
                                cropped.pixel(x, y),
                                full.pixel(cx + x, cy + y),
                                "{method:?} {pattern:?} crop at ({cx}, {cy}), pixel ({x}, {y})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_grey_ramp_comes_through_exactly_away_from_the_edges() {
        // Both methods reproduce a linear signal: bilinear averages it symmetrically, and
        // Malvar–He–Cutler's correction, a second difference, is zero on it. A tap in the
        // wrong place or with the wrong sign shifts the value. Mirrored edges aren't linear.
        let (width, height) = (12u32, 10u32);
        let value = |x: u32, y: u32| (100 + 8 * x + 24 * y) as u16;
        let rgb = Image::from_fn(width, height, 3, |x, y, _| value(x, y)).unwrap();
        for pattern in PATTERNS {
            let m = mosaic(rgb.view(), pattern, 12).unwrap();
            for method in Demosaic::ALL {
                let out: Image<u16> = demosaic(m.view(), method).unwrap();
                for y in 2..height - 2 {
                    for x in 2..width - 2 {
                        assert_eq!(
                            out.pixel(x, y),
                            Some(&[value(x, y); 3][..]),
                            "{method:?} {pattern:?} at ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn mosaics_too_small_for_the_window_or_too_deep_for_the_output_are_refused() {
        let m = mosaic(flat(2, 5, [1, 2, 3]).view(), BayerPattern::Rggb, 12).unwrap();
        let err = demosaic::<u16, u16>(m.view(), Demosaic::MalvarHeCutler).unwrap_err();
        assert_eq!(
            err.to_string(),
            "MalvarHeCutler needs a mosaic of at least 3 × 3, not 2 × 5"
        );
        assert!(demosaic::<u16, u16>(m.view(), Demosaic::Bilinear).is_ok());
        let low = mosaic(flat(5, 2, [1, 2, 3]).view(), BayerPattern::Rggb, 12).unwrap();
        assert!(demosaic::<u16, f32>(low.view(), Demosaic::MalvarHeCutler).is_err());
        let single = mosaic(flat(1, 4, [1, 2, 3]).view(), BayerPattern::Rggb, 12).unwrap();
        assert!(demosaic::<u16, f32>(single.view(), Demosaic::Bilinear).is_err());
        let err = demosaic::<u16, u8>(low.view(), Demosaic::Bilinear).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a mosaic of 12 bits doesn't fit u8 samples: demosaic it to u16 or f32"
        );
        let mut out = Image::<u16>::zeroed(5, 2, 1).unwrap();
        let err = demosaic_into(low.view(), Demosaic::Bilinear, out.view_mut()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "demosaicing writes 5 × 2 of 3 channels, not 5 × 2 of 1 channel"
        );
    }

    #[test]
    fn bytes_demosaic_as_words_do() {
        let rgb = test_pattern(24, 18, 8);
        let bytes = rgb.map(|v| v as u8);
        for pattern in PATTERNS {
            let words = mosaic(rgb.view(), pattern, 8).unwrap();
            let sites = mosaic(bytes.view(), pattern, 8).unwrap();
            for method in Demosaic::ALL {
                let wide: Image<u16> = demosaic(words.view(), method).unwrap();
                let narrow: Image<u8> = demosaic(sites.view(), method).unwrap();
                assert_eq!(narrow.map(u16::from), wide, "{method:?} {pattern:?}");
                let both: Image<u16> = demosaic(sites.view(), method).unwrap();
                assert_eq!(both, wide);
            }
        }
    }

    #[test]
    fn padded_rows_in_and_out_give_what_packed_ones_do() {
        let rgb = test_pattern(13, 9, 12);
        let packed = mosaic(rgb.view(), BayerPattern::Gbrg, 12).unwrap();
        let stride = 13 + 3;
        let mut sites = vec![4_095u16; stride * 9 - 3];
        for (y, row) in packed.sites().rows().enumerate() {
            sites[y * stride..y * stride + 13].copy_from_slice(row);
        }
        let wide = MosaicRef::new(*packed.layout(), stride, &sites).unwrap();
        for method in Demosaic::ALL {
            let expected: Image<u16> = demosaic(packed.view(), method).unwrap();
            let mut out = vec![7u16; 40 * 9];
            demosaic_into(wide, method, ImageMut::new(13, 9, 3, 40, &mut out).unwrap()).unwrap();
            let got = Image::with_stride(13, 9, 3, 40, out.clone()).unwrap();
            assert_eq!(got, expected, "{method:?}");
            assert!(
                out.chunks(40).all(|row| row[39] == 7),
                "the padding is left"
            );
        }
    }

    #[test]
    fn demosaicing_meets_its_psnr_bounds_on_the_test_pattern() {
        // The bounds, a little under what each gives at 640 × 480 (in the notes):
        // Malvar–He–Cutler's correction is worth 2 dB over bilinear's.
        let rgb = test_pattern(640, 480, 12);
        for pattern in PATTERNS {
            let m = mosaic(rgb.view(), pattern, 12).unwrap();
            let db = |method| {
                let out: Image<u16> = demosaic(m.view(), method).unwrap();
                psnr(rgb.view(), out.view(), 4_095).unwrap()
            };
            let (bilinear, mhc) = (db(Demosaic::Bilinear), db(Demosaic::MalvarHeCutler));
            eprintln!("{pattern:?}: bilinear {bilinear:.2} dB, Malvar–He–Cutler {mhc:.2} dB");
            assert!(
                bilinear >= BILINEAR_BOUND,
                "{pattern:?}: bilinear {bilinear:.2} dB"
            );
            assert!(
                mhc >= MHC_BOUND,
                "{pattern:?}: Malvar–He–Cutler {mhc:.2} dB"
            );
            assert!(
                mhc >= bilinear + 2.0,
                "{pattern:?}: {mhc:.2} dB against {bilinear:.2} dB"
            );
        }
    }

    /// The PSNR each method keeps to on the 640 × 480 test pattern, in decibels.
    const BILINEAR_BOUND: f64 = 29.0;
    const MHC_BOUND: f64 = 31.5;

    #[test]
    fn the_sim_cameras_default_frame_meets_the_bound_too() {
        // P1.13's default: 1,600 × 1,200 sites of 12 bits, RGGB.
        let rgb = test_pattern(1_600, 1_200, 12);
        let m = mosaic(rgb.view(), BayerPattern::Rggb, 12).unwrap();
        let out: Image<u16> = demosaic(m.view(), Demosaic::MalvarHeCutler).unwrap();
        let db = psnr(rgb.view(), out.view(), 4_095).unwrap();
        eprintln!("1,600 × 1,200: Malvar–He–Cutler {db:.2} dB");
        assert!(db >= MHC_BOUND, "{db:.2} dB");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn integers_are_the_floats_rounded_and_clamped(
            width in 3u32..14, height in 3u32..11, pattern in 0usize..4,
            seed in any::<u64>(), bits in 1u8..=16,
        ) {
            let l = MosaicLayout { significant_bits: bits, ..layout(width, height, PATTERNS[pattern]) };
            let mut state = seed | 1;
            let max = u64::from(l.max());
            let sites = (0..l.sites())
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state % (max + 1)) as u16
                })
                .collect();
            let m = Mosaic::new(l, sites).unwrap();
            for method in Demosaic::ALL {
                let floats: Image<f32> = demosaic(m.view(), method).unwrap();
                let words: Image<u16> = demosaic(m.view(), method).unwrap();
                let rounded = floats.map(|f| (f + 0.5).floor().clamp(0.0, max as f32) as u16);
                prop_assert_eq!(&words, &rounded, "{:?}", method);
            }
        }

        #[test]
        fn a_flat_mosaic_stays_flat(
            width in 2u32..12, height in 3u32..12, pattern in 0usize..4, rgb in any::<[u16; 3]>(),
        ) {
            let rgb = rgb.map(|v| v % 4_096);
            let image = flat(width, height, rgb);
            let m = mosaic(image.view(), PATTERNS[pattern], 12).unwrap();
            prop_assert_eq!(demosaic::<u16, u16>(m.view(), Demosaic::Bilinear).unwrap(), image.clone());
            if height >= 3 && width >= 3 {
                prop_assert_eq!(demosaic::<u16, u16>(m.view(), Demosaic::MalvarHeCutler).unwrap(), image);
            }
        }
    }
}
