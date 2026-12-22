//! The Bayer mosaic taken apart: its four colour planes, and a half-resolution RGB
//! superpixel, one pixel per 2 × 2 tile. Binned, keeping its pattern. And the other way, an
//! RGB image sampled into a mosaic, as a sensor would see it, for tests and test patterns.
//!
//! An odd last column or row has no tile of its own, and the planes, the superpixel and
//! binning leave it out.
//!
//! **For a kernel,** each is integer arithmetic, and a kernel that does the same matches it
//! to the bit:
//!
//! - the split copies each tile's four sites to the planes;
//! - the superpixel's green is the mean of the tile's two, `(g₁ + g₂ + 1) >> 1`;
//! - binning by `k` sums, in 32 bits, the `k × k` sites of a colour that a site of the
//!   result stands for; a mean is `(sum + n / 2) / n`, `n` being `k²`, which rounds halves
//!   up.

use crate::image::{Image, ImageMut, ImageRef, Integer, channels_text};
use crate::mosaic::{BinMode, Mosaic, MosaicLayout, MosaicRef, colour};
use rayon::prelude::*;
use tetera_core::frame::{BayerPattern, Channel};
use tetera_core::{Error, Result};

/// Where `channel`'s plane is among a mosaic's four: red 0, green on red's row 1, green on
/// blue's row 2, blue 3.
pub fn plane_index(channel: Channel) -> usize {
    match channel {
        Channel::Red => 0,
        Channel::GreenOnRed => 1,
        Channel::GreenOnBlue => 2,
        Channel::Blue => 3,
    }
}

/// The plane each site of a tile goes to, by its row and column in the tile.
fn tile_planes(pattern: BayerPattern) -> [[usize; 2]; 2] {
    let at = |x, y| plane_index(pattern.channel_at(x, y));
    [[at(0, 0), at(1, 0)], [at(0, 1), at(1, 1)]]
}

/// A mosaic's four colour planes, a site of every tile in each, `width / 2 × height / 2`:
/// red, green on red's row, green on blue's row, and blue, in [`plane_index`]'s order.
#[derive(Clone)]
pub struct BayerPlanes<S> {
    planes: [Image<S>; 4],
}

impl<S: Integer> PartialEq for BayerPlanes<S> {
    fn eq(&self, other: &Self) -> bool {
        self.planes == other.planes
    }
}

impl<S: Integer> BayerPlanes<S> {
    /// Sites across a plane.
    pub fn width(&self) -> u32 {
        self.planes[0].width()
    }

    /// Rows of a plane.
    pub fn height(&self) -> u32 {
        self.planes[0].height()
    }

    /// The plane of `channel`'s sites.
    pub fn plane(&self, channel: Channel) -> &Image<S> {
        &self.planes[plane_index(channel)]
    }

    /// The four planes, in [`plane_index`]'s order.
    pub fn planes(&self) -> &[Image<S>; 4] {
        &self.planes
    }

    /// The four planes, taken.
    pub fn into_planes(self) -> [Image<S>; 4] {
        self.planes
    }
}

impl<S: Integer> std::fmt::Debug for BayerPlanes<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "BayerPlanes(4 × {} × {} of {})",
            self.width(),
            self.height(),
            S::NAME
        )
    }
}

/// `rgb`, an image of three channels, sampled into a mosaic of `pattern`: each site keeps its
/// own colour's sample, clamped to the largest value `significant_bits` hold.
pub fn mosaic<S: Integer>(
    rgb: ImageRef<'_, S>,
    pattern: BayerPattern,
    significant_bits: u8,
) -> Result<Mosaic<S>> {
    if rgb.channels() != 3 {
        return Err(Error::invalid_argument(format!(
            "a mosaic is sampled from RGB, not from {}",
            channels_text(rgb.channels())
        )));
    }
    let layout = MosaicLayout {
        width: rgb.width(),
        height: rgb.height(),
        pattern,
        significant_bits,
    };
    let mut mosaic = Mosaic::zeroed(layout)?;
    let max = u32::from(layout.max());
    mosaic.sites_mut().par_rows().for_each(|(y, row)| {
        let pixels = rgb.row(y).as_chunks::<3>().0;
        for (x, (site, pixel)) in row.iter_mut().zip(pixels).enumerate() {
            let own: u32 = pixel[colour(pattern.channel_at(x as u32, y))].into();
            *site = S::saturating_from(own.min(max));
        }
    });
    Ok(mosaic)
}

/// `mosaic`'s four colour planes.
pub fn split<S: Integer>(mosaic: MosaicRef<'_, S>) -> BayerPlanes<S> {
    let (w, h) = (mosaic.layout().width / 2, mosaic.layout().height / 2);
    let mut planes: [Image<S>; 4] =
        std::array::from_fn(|_| Image::zeroed(w, h, 1).expect("a quarter of a mosaic's sites"));
    let [r, gr, gb, b] = &mut planes;
    split_into(
        mosaic,
        [r.view_mut(), gr.view_mut(), gb.view_mut(), b.view_mut()],
    )
    .expect("planes of the mosaic's size");
    BayerPlanes { planes }
}

/// `mosaic`'s four colour planes written to `planes`, each `width / 2 × height / 2` of one
/// channel, in [`plane_index`]'s order.
pub fn split_into<S: Integer>(
    mosaic: MosaicRef<'_, S>,
    planes: [ImageMut<'_, S>; 4],
) -> Result<()> {
    let layout = *mosaic.layout();
    let (w, h) = (layout.width / 2, layout.height / 2);
    for plane in &planes {
        plane.expect("the split", w, h, 1)?;
    }
    let order = tile_planes(layout.pattern);
    let [mut r, mut gr, mut gb, mut b] = planes;
    r.par_rows()
        .zip(gr.par_rows())
        .zip(gb.par_rows())
        .zip(b.par_rows())
        .for_each(|((((py, r), (_, gr)), (_, gb)), (_, b))| {
            let rows = [mosaic.row(2 * py), mosaic.row(2 * py + 1)];
            for px in 0..w as usize {
                let mut sites = [S::default(); 4];
                for (row, planes) in rows.iter().zip(&order) {
                    sites[planes[0]] = row[2 * px];
                    sites[planes[1]] = row[2 * px + 1];
                }
                [r[px], gr[px], gb[px], b[px]] = sites;
            }
        });
    Ok(())
}

/// `mosaic` at half its resolution, one RGB pixel per tile: the tile's red, the mean of its
/// greens rounding halves up, and its blue.
pub fn superpixel<S: Integer>(mosaic: MosaicRef<'_, S>) -> Image<S> {
    let (w, h) = (mosaic.layout().width / 2, mosaic.layout().height / 2);
    let mut image = Image::zeroed(w, h, 3).expect("a quarter of a mosaic's sites");
    superpixel_into(mosaic, image.view_mut()).expect("an image of the mosaic's tiles");
    image
}

/// `mosaic`'s superpixel written to `out`, `width / 2 × height / 2` of three channels.
pub fn superpixel_into<S: Integer>(
    mosaic: MosaicRef<'_, S>,
    mut out: ImageMut<'_, S>,
) -> Result<()> {
    let layout = *mosaic.layout();
    out.expect("the superpixel", layout.width / 2, layout.height / 2, 3)?;
    let order = tile_planes(layout.pattern);
    out.par_rows().for_each(|(py, row)| {
        let rows = [mosaic.row(2 * py), mosaic.row(2 * py + 1)];
        for (px, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let mut sites = [0u32; 4];
            for (row, planes) in rows.iter().zip(&order) {
                sites[planes[0]] = row[2 * px].into();
                sites[planes[1]] = row[2 * px + 1].into();
            }
            let [r, g1, g2, b] = sites;
            *pixel = [r, (g1 + g2 + 1) >> 1, b].map(S::saturating_from);
        }
    });
    Ok(())
}

/// `mosaic` binned by `factor`, 1 to 4, keeping its pattern: each site of the result sums,
/// or averages rounding halves up, the `factor × factor` sites of its colour in the block of
/// tiles it stands for, as [`MosaicLayout::binned`] says. A sum must fit the sites.
pub fn bin<S: Integer>(mosaic: MosaicRef<'_, S>, factor: u32, mode: BinMode) -> Result<Mosaic<S>> {
    let binned = binned_layout::<S>(mosaic.layout(), factor, mode)?;
    let mut sites = Image::zeroed(binned.width, binned.height, 1)?;
    bin_into(mosaic, factor, mode, sites.view_mut())?;
    Ok(Mosaic::from_parts(binned, sites))
}

/// `mosaic` binned by `factor` into `out`, whose size must be the binned layout's, which it
/// gives.
pub fn bin_into<S: Integer>(
    mosaic: MosaicRef<'_, S>,
    factor: u32,
    mode: BinMode,
    mut out: ImageMut<'_, S>,
) -> Result<MosaicLayout> {
    let binned = binned_layout::<S>(mosaic.layout(), factor, mode)?;
    out.expect("binning", binned.width, binned.height, 1)?;
    let k = factor as usize;
    let n = factor * factor;
    out.par_rows().for_each(|(y, row)| {
        // The output's row `y` is colour row `y & 1` of block row `y >> 1`.
        let (dy, ty) = (y & 1, (y >> 1) * factor);
        let rows: Vec<&[S]> = (0..factor).map(|j| mosaic.row(2 * (ty + j) + dy)).collect();
        for (x, site) in row.iter_mut().enumerate() {
            let (dx, tx) = (x & 1, (x >> 1) * k);
            let mut sum = 0u32;
            for input in &rows {
                for i in 0..k {
                    let site: u32 = input[2 * (tx + i) + dx].into();
                    sum += site;
                }
            }
            *site = S::saturating_from(match mode {
                BinMode::Sum => sum,
                BinMode::Mean => (sum + n / 2) / n,
            });
        }
    });
    Ok(binned)
}

/// The layout binning gives, refused if a sum outgrows the sites.
fn binned_layout<S: Integer>(
    layout: &MosaicLayout,
    factor: u32,
    mode: BinMode,
) -> Result<MosaicLayout> {
    let binned = layout.binned(factor, mode)?;
    if binned.significant_bits > S::BITS {
        return Err(Error::invalid_argument(format!(
            "sums of {factor} × {factor} sites of {} bits need {}, more than {} holds: bin by \
             the mean",
            layout.significant_bits,
            binned.significant_bits,
            S::NAME
        )));
    }
    Ok(binned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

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

    fn layout(width: u32, height: u32, pattern: BayerPattern, bits: u8) -> MosaicLayout {
        MosaicLayout {
            width,
            height,
            pattern,
            significant_bits: bits,
        }
    }

    /// A mosaic of `width × height` whose sites are numbered row by row.
    fn numbered(width: u32, height: u32, pattern: BayerPattern) -> Mosaic {
        let layout = layout(width, height, pattern, 16);
        Mosaic::new(layout, (0..layout.sites()).map(|v| v as u16).collect()).unwrap()
    }

    /// The same mosaic, its rows `pad` sites longer than their width, the padding `fill`.
    fn padded<S: Integer>(m: &Mosaic<S>, pad: usize, fill: S) -> Mosaic<S> {
        let l = *m.layout();
        let stride = l.width as usize + pad;
        let mut sites = vec![fill; stride * l.height as usize];
        for (y, row) in m.sites().rows().enumerate() {
            sites[y * stride..y * stride + row.len()].copy_from_slice(row);
        }
        Mosaic::with_stride(l, stride, sites).unwrap()
    }

    #[test]
    fn sampling_keeps_each_sites_own_colour() {
        let rgb = Image::new(
            2,
            2,
            3,
            vec![10, 20, 30, 11, 21, 31, 12, 22, 32, 13, 23, 33],
        )
        .unwrap();
        let sites = |pattern| {
            mosaic(rgb.view(), pattern, 12)
                .unwrap()
                .into_sites()
                .into_samples()
        };
        assert_eq!(sites(BayerPattern::Rggb), [10u16, 21, 22, 33]);
        assert_eq!(sites(BayerPattern::Bggr), [30, 21, 22, 13]);
        assert_eq!(sites(BayerPattern::Grbg), [20, 11, 32, 23]);
        assert_eq!(sites(BayerPattern::Gbrg), [20, 31, 12, 23]);
        let bright = Image::new(1, 1, 3, vec![5_000u16, 0, 0]).unwrap();
        let m = mosaic(bright.view(), BayerPattern::Rggb, 12).unwrap();
        assert_eq!(m.sites().samples(), [4_095], "clamped");
        let grey = Image::new(1, 1, 1, vec![0u16]).unwrap();
        let err = mosaic(grey.view(), BayerPattern::Rggb, 12).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a mosaic is sampled from RGB, not from 1 channel"
        );
        let bytes = Image::new(1, 1, 3, vec![1u8, 2, 3]).unwrap();
        assert!(
            mosaic(bytes.view(), BayerPattern::Rggb, 12).is_err(),
            "12 bits in bytes"
        );
        let m = mosaic(bytes.view(), BayerPattern::Bggr, 8).unwrap();
        assert_eq!(m.sites().samples(), [3u8]);
    }

    #[test]
    fn the_split_puts_each_colour_in_its_plane_for_every_pattern() {
        for pattern in PATTERNS {
            let m = numbered(6, 4, pattern);
            let planes = split(m.view());
            assert_eq!((planes.width(), planes.height()), (3, 2));
            for (i, channel) in CHANNELS.into_iter().enumerate() {
                assert_eq!(plane_index(channel), i);
                let plane = planes.plane(channel);
                for py in 0..2u32 {
                    for px in 0..3u32 {
                        let site = u32::from(plane.pixel(px, py).unwrap()[0]);
                        let (x, y) = (site % 6, site / 6);
                        assert_eq!((x / 2, y / 2), (px, py), "{pattern:?}: from its own tile");
                        assert_eq!(pattern.channel_at(x, y), channel, "{pattern:?} plane {i}");
                    }
                }
            }
        }
        let rggb = split(numbered(4, 4, BayerPattern::Rggb).view());
        let all: Vec<u16> = rggb
            .planes()
            .iter()
            .flat_map(|p| p.samples().to_vec())
            .collect();
        assert_eq!(all, [0, 2, 8, 10, 1, 3, 9, 11, 4, 6, 12, 14, 5, 7, 13, 15]);
        assert!(format!("{rggb:?}").contains("4 × 2 × 2 of u16"));
    }

    #[test]
    fn an_odd_edge_is_left_out_and_a_mosaic_without_tiles_has_empty_planes() {
        let planes = split(numbered(5, 3, BayerPattern::Rggb).view());
        let all: Vec<u16> = planes
            .into_planes()
            .iter()
            .flat_map(|p| p.samples().to_vec())
            .collect();
        assert_eq!(all, [0, 2, 1, 3, 5, 7, 6, 8]);
        let none = split(numbered(3, 1, BayerPattern::Rggb).view());
        assert_eq!((none.width(), none.height()), (1, 0));
        let narrow = split(numbered(1, 4, BayerPattern::Rggb).view());
        assert_eq!((narrow.width(), narrow.height()), (0, 2));
        let image = superpixel(numbered(1, 4, BayerPattern::Rggb).view());
        assert_eq!(
            (image.width(), image.height(), image.samples().len()),
            (0, 2, 0)
        );
        let binned = bin(numbered(1, 4, BayerPattern::Rggb).view(), 1, BinMode::Mean).unwrap();
        assert_eq!(binned.layout().sites(), 0);
    }

    #[test]
    fn the_superpixel_averages_the_greens_rounding_halves_up() {
        let image = superpixel(numbered(4, 4, BayerPattern::Rggb).view());
        assert_eq!(image.samples(), [0, 3, 5, 2, 5, 7, 8, 11, 13, 10, 13, 15]);
        let gbrg = superpixel(numbered(4, 2, BayerPattern::Gbrg).view());
        // GBRG's tile (0, 0): green 0, blue 1, red 4, green 5.
        assert_eq!(gbrg.pixel(0, 0), Some(&[4u16, 3, 1][..]));
        let top = Mosaic::new(
            layout(2, 2, BayerPattern::Rggb, 16),
            vec![0, u16::MAX, u16::MAX, 0],
        )
        .unwrap();
        assert_eq!(
            superpixel(top.view()).samples(),
            [0, u16::MAX, 0],
            "no overflow"
        );
        let bytes =
            Mosaic::new(layout(2, 2, BayerPattern::Rggb, 8), vec![9u8, 255, 254, 1]).unwrap();
        assert_eq!(
            superpixel(bytes.view()).samples(),
            [9, 255, 1],
            "254.5 rounds up"
        );
    }

    #[test]
    fn binning_keeps_each_colour_to_itself() {
        // Each colour a constant of its own: a bin that mixed colours would show it.
        let own = |c: Channel| [100u16, 200, 300, 400][plane_index(c)];
        for pattern in PATTERNS {
            let l = layout(12, 8, pattern, 12);
            let sites = (0..8u32)
                .flat_map(|y| (0..12u32).map(move |x| own(pattern.channel_at(x, y))))
                .collect();
            let m = Mosaic::new(l, sites).unwrap();
            for factor in 1..=4 {
                let sum = bin(m.view(), factor, BinMode::Sum).unwrap();
                let mean = bin(m.view(), factor, BinMode::Mean).unwrap();
                assert_eq!(sum.layout().pattern, pattern);
                let n = (factor * factor) as u16;
                for y in 0..sum.layout().height {
                    for x in 0..sum.layout().width {
                        let expected = own(pattern.channel_at(x, y));
                        assert_eq!(
                            (sum.view().site(x, y), mean.view().site(x, y)),
                            (Some(expected * n), Some(expected)),
                            "{pattern:?} by {factor} at ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn binning_sums_and_averages_the_right_sites() {
        // 8 × 4, numbered: output (0, 0), red, sums sites (0, 0), (2, 0), (0, 2), (2, 2).
        let m = numbered(8, 4, BayerPattern::Rggb);
        let twelve = Mosaic::new(
            MosaicLayout {
                significant_bits: 12,
                ..*m.layout()
            },
            m.sites().samples().to_vec(),
        )
        .unwrap();
        let sum = bin(twelve.view(), 2, BinMode::Sum).unwrap();
        assert_eq!(sum.sites().samples(), [36, 40, 52, 56, 68, 72, 84, 88]);
        let l = sum.layout();
        assert_eq!((l.width, l.height, l.significant_bits), (4, 2, 14));
        let mean = bin(twelve.view(), 2, BinMode::Mean).unwrap();
        assert_eq!(mean.sites().samples(), [9, 10, 13, 14, 17, 18, 21, 22]);
        // A mean of 2.5 rounds up: sites 1, 2, 3, 4 at one colour's places.
        let mut sites = vec![0u16; 16];
        for (i, v) in [(0, 1), (2, 2), (8, 3), (10, 4)] {
            sites[i] = v;
        }
        let m = Mosaic::new(layout(4, 4, BayerPattern::Rggb, 12), sites).unwrap();
        assert_eq!(
            bin(m.view(), 2, BinMode::Mean).unwrap().sites().samples()[0],
            3
        );
        let err = bin(numbered(4, 4, BayerPattern::Rggb).view(), 2, BinMode::Sum).unwrap_err();
        assert_eq!(
            err.to_string(),
            "sums of 2 × 2 sites of 16 bits need 18: bin by the mean"
        );
        let bytes = Mosaic::new(layout(4, 4, BayerPattern::Rggb, 8), vec![255u8; 16]).unwrap();
        let err = bin(bytes.view(), 2, BinMode::Sum).unwrap_err();
        assert_eq!(
            err.to_string(),
            "sums of 2 × 2 sites of 8 bits need 10, more than u8 holds: bin by the mean"
        );
        assert_eq!(
            bin(bytes.view(), 2, BinMode::Mean)
                .unwrap()
                .sites()
                .samples(),
            [255; 4]
        );
        let six = Mosaic::new(layout(4, 4, BayerPattern::Rggb, 6), vec![63u8; 16]).unwrap();
        let summed = bin(six.view(), 2, BinMode::Sum).unwrap();
        assert_eq!(
            (summed.layout().significant_bits, summed.sites().samples()),
            (8, &[252u8; 4][..])
        );
    }

    #[test]
    fn writing_into_views_checks_their_size_and_leaves_their_padding() {
        let m = numbered(6, 4, BayerPattern::Grbg);
        let mut wrong = Image::<u16>::zeroed(3, 3, 1).unwrap();
        let mut planes: [Image<u16>; 4] = std::array::from_fn(|_| Image::zeroed(3, 2, 1).unwrap());
        let [a, b, c, _] = &mut planes;
        let err = split_into(
            m.view(),
            [a.view_mut(), b.view_mut(), c.view_mut(), wrong.view_mut()],
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the split writes 3 × 2 of 1 channel, not 3 × 3 of 1 channel"
        );
        let err = superpixel_into(m.view(), wrong.view_mut()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the superpixel writes 3 × 2 of 3 channels, not 3 × 3 of 1 channel"
        );
        let err = bin_into(m.view(), 2, BinMode::Mean, wrong.view_mut()).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("binning writes 2 × 2 of 1 channel"),
            "{err}"
        );

        // Into padded rows, the padding kept.
        let mut samples = vec![7u16; 4 * 2 * 3];
        let out = ImageMut::new(2, 2, 3, 12, &mut samples).unwrap();
        superpixel_into(numbered(4, 4, BayerPattern::Rggb).view(), out).unwrap();
        assert_eq!(&samples[6..12], [7; 6]);
        assert_eq!(&samples[12..18], [8, 11, 13, 10, 13, 15]);
    }

    #[test]
    fn padded_rows_give_what_packed_ones_do() {
        for pattern in PATTERNS {
            let packed = numbered(9, 7, pattern);
            let wide = padded(&packed, 5, 0xBAD);
            assert_eq!(split(wide.view()), split(packed.view()), "{pattern:?}");
            assert_eq!(superpixel(wide.view()), superpixel(packed.view()));
            for factor in 1..=3 {
                assert_eq!(
                    bin(wide.view(), factor, BinMode::Mean).unwrap(),
                    bin(packed.view(), factor, BinMode::Mean).unwrap(),
                    "{pattern:?} by {factor}"
                );
            }
        }
    }

    #[test]
    fn the_sim_cameras_default_frame_bins_and_splits() {
        // P1.13's default: 1,600 × 1,200 sites of 12 bits in 16.
        let (w, h) = (1_600u32, 1_200u32);
        let l = layout(w, h, BayerPattern::Rggb, 12);
        let sites = (0..h).flat_map(|y| (0..w).map(move |x| ((x * 7 + y * 13) % 4_096) as u16));
        let m = Mosaic::new(l, sites.collect()).unwrap();
        let binned = bin(m.view(), 2, BinMode::Sum).unwrap();
        assert_eq!((binned.layout().width, binned.layout().height), (800, 600));
        let total = |m: &Mosaic| -> u64 { m.sites().rows().flatten().map(|&v| u64::from(v)).sum() };
        assert_eq!(total(&binned), total(&m), "a sum by 2 keeps every site");
        let planes = split(m.view());
        assert_eq!((planes.width(), planes.height()), (800, 600));
        assert_eq!(planes.plane(Channel::Blue).pixel(0, 0), Some(&[20u16][..]));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn binned_sums_keep_each_colours_total(
            tiles_w in 1u32..12, tiles_h in 1u32..10, factor in 1u32..=4,
            pattern in 0usize..4, seed in any::<u64>(), pad in 0usize..3,
        ) {
            let pattern = PATTERNS[pattern];
            let l = layout(2 * tiles_w + 1, 2 * tiles_h, pattern, 12);
            let mut state = seed | 1;
            let sites: Vec<u16> = (0..l.sites())
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state % 4_096) as u16
                })
                .collect();
            let m = padded(&Mosaic::new(l, sites).unwrap(), pad, 4_095);
            let sum = bin(m.view(), factor, BinMode::Sum).unwrap();
            // The binned area: whole blocks of tiles, from the top left.
            let (cover_w, cover_h) = (sum.layout().width * factor, sum.layout().height * factor);
            for channel in CHANNELS {
                let total = |m: &Mosaic, w: u32, h: u32| -> u64 {
                    (0..h).flat_map(|y| (0..w).map(move |x| (x, y)))
                        .filter(|&(x, y)| pattern.channel_at(x, y) == channel)
                        .map(|(x, y)| u64::from(m.view().site(x, y).unwrap()))
                        .sum()
                };
                prop_assert_eq!(
                    total(&sum, sum.layout().width, sum.layout().height),
                    total(&m, cover_w, cover_h),
                    "{:?} by {}", channel, factor
                );
            }
        }

        #[test]
        fn the_superpixel_is_the_planes_merged(
            tiles_w in 1u32..9, tiles_h in 1u32..9, pattern in 0usize..4, seed in any::<u16>(),
        ) {
            let pattern = PATTERNS[pattern];
            let l = layout(2 * tiles_w, 2 * tiles_h, pattern, 16);
            let sites = (0..l.sites()).map(|i| (i as u16).wrapping_mul(seed | 1)).collect();
            let m = Mosaic::new(l, sites).unwrap();
            let (planes, image) = (split(m.view()), superpixel(m.view()));
            for y in 0..planes.height() {
                for x in 0..planes.width() {
                    let at = |c| u32::from(planes.plane(c).pixel(x, y).unwrap()[0]);
                    let green = (at(Channel::GreenOnRed) + at(Channel::GreenOnBlue)).div_ceil(2);
                    let expected = [at(Channel::Red), green, at(Channel::Blue)];
                    let pixel: Vec<u32> = image.pixel(x, y).unwrap().iter().map(|&v| v.into()).collect();
                    prop_assert_eq!(pixel, expected.to_vec());
                }
            }
        }
    }
}
