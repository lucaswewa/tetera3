//! Raw Bayer mosaics: a [`MosaicLayout`] says their size, their pattern and their
//! significant bits; [`MosaicRef`] reads one's sites, of a byte or a 16-bit word each, on
//! padded rows; [`Mosaic`] owns them. A crop moves the pattern for an odd column or row.
//!
//! **Beyond the edges** an algorithm reads the mosaic mirrored without repeating the edge
//! ([`mirror`]): column −1 reads column 1, and column `width` reads `width − 2`. A site and
//! its mirror are an even distance apart, so they have the same colour.

use crate::image::{Image, ImageMut, ImageRef, Integer, Of, Shape};
use std::fmt;
use tetera_core::frame::{BayerPattern, Channel, PixelFormat, PixelView};
use tetera_core::{Error, Rect, Result};

/// A Bayer mosaic's shape: its size, its pattern, and how many of each site's bits carry a
/// value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MosaicLayout {
    /// Sites in a row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Its first 2 × 2 tile.
    pub pattern: BayerPattern,
    /// Bits that carry a value: 1 to 8 in bytes, 1 to 16 in 16-bit words.
    pub significant_bits: u8,
}

/// How binning combines a block's sites of one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinMode {
    /// Their sum, which needs more significant bits.
    Sum,
    /// Their mean, rounded halves up, in the mosaic's own bits.
    Mean,
}

impl MosaicLayout {
    /// How many sites it has.
    pub fn sites(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// How many whole 2 × 2 tiles it has: an odd last column or row has none of its own.
    pub fn tiles(&self) -> usize {
        (self.width / 2) as usize * (self.height / 2) as usize
    }

    /// The largest value a site can hold: its full scale.
    pub fn max(&self) -> u16 {
        u16::MAX >> (16 - self.significant_bits.clamp(1, 16))
    }

    /// The colour of the site at column `x`, row `y`.
    pub fn channel_at(&self, x: u32, y: u32) -> Channel {
        self.pattern.channel_at(x, y)
    }

    /// The layout after binning by `factor`, 1 to 4, keeping the Bayer pattern: each 2 × 2
    /// tile of the result stands for `factor × factor` tiles, and the tiles left over at the
    /// right and the bottom are left out. A sum adds the bits it needs, up to 16.
    pub fn binned(&self, factor: u32, mode: BinMode) -> Result<Self> {
        if !(1..=4).contains(&factor) {
            return Err(Error::invalid_argument(format!(
                "binning takes a factor of 1 to 4, not {factor}"
            )));
        }
        let extra = match mode {
            BinMode::Mean => 0,
            // The bits that factor² more values need: ⌈log2(factor²)⌉.
            BinMode::Sum => 32 - (factor * factor - 1).leading_zeros() as u8,
        };
        let bits = self.significant_bits + extra;
        if bits > 16 {
            return Err(Error::invalid_argument(format!(
                "sums of {factor} × {factor} sites of {} bits need {bits}: bin by the mean",
                self.significant_bits
            )));
        }
        Ok(Self {
            width: 2 * (self.width / 2 / factor),
            height: 2 * (self.height / 2 / factor),
            pattern: self.pattern,
            significant_bits: bits,
        })
    }

    /// The layout of the region `roi`: its size, and its pattern, moved for an odd column or
    /// row.
    pub fn cropped(&self, roi: Rect) -> Result<Self> {
        let whole = Rect::new(0, 0, self.width, self.height);
        if roi.is_empty() || !whole.contains_rect(&roi) {
            return Err(Error::invalid_argument(format!(
                "{roi:?} isn't inside the {} × {} mosaic",
                self.width, self.height
            )));
        }
        Ok(Self {
            width: roi.width,
            height: roi.height,
            pattern: self.pattern.cropped(roi.x, roi.y),
            significant_bits: self.significant_bits,
        })
    }

    /// The layout of a raw frame of `format`, `width × height`: refused if it isn't a Bayer
    /// mosaic.
    pub fn of_frame(format: PixelFormat, width: u32, height: u32) -> Result<Self> {
        let (pattern, significant_bits) = match format {
            PixelFormat::Bayer16 {
                pattern,
                significant_bits,
            } => (pattern, significant_bits),
            PixelFormat::Bayer8 { pattern } => (pattern, 8),
            other => {
                return Err(Error::invalid_argument(format!(
                    "a {other:?} frame isn't a Bayer mosaic"
                )));
            }
        };
        Ok(Self {
            width,
            height,
            pattern,
            significant_bits,
        })
    }

    /// Checks its bits fit sites of `S`.
    fn check_bits<S: Integer>(&self) -> Result<()> {
        if !(1..=S::BITS).contains(&self.significant_bits) {
            return Err(Error::invalid_argument(format!(
                "a mosaic of {}-bit sites has 1 to {} significant bits, not {}",
                S::BITS,
                S::BITS,
                self.significant_bits
            )));
        }
        Ok(())
    }
}

/// Red, green or blue, as 0, 1 or 2: the two greens are one colour.
pub fn colour(channel: Channel) -> usize {
    match channel {
        Channel::Red => 0,
        Channel::GreenOnRed | Channel::GreenOnBlue => 1,
        Channel::Blue => 2,
    }
}

/// Index `i` mirrored into `0..n` without repeating the edge: −1 is 1, and `n` is `n − 2`.
/// For `n` of at least 2 and `i` from `−(n − 1)` to `2n − 2`, which a reach of 2 keeps to
/// for `n` of at least 3, and a reach of 1 for `n` of at least 2.
pub fn mirror(i: i32, n: i32) -> i32 {
    let i = i.abs();
    if i >= n { 2 * (n - 1) - i } else { i }
}

/// A raw mosaic to read, borrowing its sites: one sample each, a byte or a 16-bit word, on
/// rows `stride` sites apart.
#[derive(Clone, Copy)]
pub struct MosaicRef<'a, S> {
    layout: MosaicLayout,
    sites: ImageRef<'a, S>,
}

impl<'a, S: Integer> MosaicRef<'a, S> {
    /// A mosaic of `layout` whose sites are `sites`, its rows `stride` apart, checked: its
    /// bits fit `S`, the stride holds a row, and the sites hold every row, the last one's
    /// padding optional. Sites above the largest value its bits hold are read as they are.
    pub fn new(layout: MosaicLayout, stride: usize, sites: &'a [S]) -> Result<Self> {
        layout.check_bits::<S>()?;
        let shape = mosaic_shape(&layout, stride, sites.len())?;
        Ok(Self {
            layout,
            sites: ImageRef::from_parts(shape, sites),
        })
    }

    /// A mosaic of `layout` whose sites are packed with no padding.
    pub fn packed(layout: MosaicLayout, sites: &'a [S]) -> Result<Self> {
        Self::new(layout, layout.width as usize, sites)
    }

    /// Its shape.
    pub fn layout(&self) -> &MosaicLayout {
        &self.layout
    }

    /// Its sites, as an image of one channel.
    pub fn sites(&self) -> ImageRef<'a, S> {
        self.sites
    }

    /// Sites from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.sites.stride()
    }

    /// Row `y`'s sites; empty beyond the mosaic.
    pub fn row(&self, y: u32) -> &'a [S] {
        self.sites.row(y)
    }

    /// The site at column `x`, row `y`; none beyond the mosaic.
    pub fn site(&self, x: u32, y: u32) -> Option<S> {
        self.row(y).get(x as usize).copied()
    }

    /// The site at column `x`, row `y`, mirrored at the edges without repeating them
    /// ([`mirror`]).
    pub fn mirrored(&self, x: i32, y: i32) -> S {
        let (w, h) = (self.layout.width as i32, self.layout.height as i32);
        self.row(mirror(y, h) as u32)[mirror(x, w) as usize]
    }

    /// The part of it inside `roi`, sharing its sites and its stride, with its pattern moved
    /// for an odd column or row.
    pub fn crop(&self, roi: Rect) -> Result<Self> {
        let layout = self.layout.cropped(roi)?;
        let sites = self.sites.crop(roi)?;
        Ok(Self { layout, sites })
    }

    /// A copy of it, packed.
    pub fn to_mosaic(&self) -> Mosaic<S> {
        Mosaic {
            layout: self.layout,
            sites: self.sites.to_image(),
        }
    }
}

impl<S: Integer> fmt::Debug for MosaicRef<'_, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_mosaic(f, "MosaicRef", &self.layout, self.stride(), S::NAME)
    }
}

fn debug_mosaic(
    f: &mut fmt::Formatter<'_>,
    what: &str,
    layout: &MosaicLayout,
    stride: usize,
    name: &str,
) -> fmt::Result {
    write!(
        f,
        "{what}({} × {} {:?}, {} bits in {name}, stride {stride})",
        layout.width, layout.height, layout.pattern, layout.significant_bits
    )
}

/// A raw mosaic that owns its sites: as [`MosaicRef`].
#[derive(Clone)]
pub struct Mosaic<S = u16> {
    layout: MosaicLayout,
    sites: Image<S>,
}

impl<S: Integer> Mosaic<S> {
    /// A mosaic of `layout` whose sites, packed, are `sites`, checked as [`MosaicRef::new`]
    /// checks.
    pub fn new(layout: MosaicLayout, sites: Vec<S>) -> Result<Self> {
        Self::with_stride(layout, layout.width as usize, sites)
    }

    /// A mosaic of `layout` whose sites are `sites`, its rows `stride` apart.
    pub fn with_stride(layout: MosaicLayout, stride: usize, sites: Vec<S>) -> Result<Self> {
        layout.check_bits::<S>()?;
        let shape = mosaic_shape(&layout, stride, sites.len())?;
        Ok(Self {
            layout,
            sites: Image::from_parts(shape, sites),
        })
    }

    /// A mosaic of `layout` whose sites are all 0.
    pub fn zeroed(layout: MosaicLayout) -> Result<Self> {
        layout.check_bits::<S>()?;
        let sites = Image::zeroed(layout.width, layout.height, 1)?;
        Ok(Self { layout, sites })
    }

    /// A raw frame's mosaic, copied and packed: a Bayer16 frame into 16-bit sites, and a
    /// Bayer8 frame into either.
    pub fn from_frame(frame: &impl PixelView) -> Result<Self> {
        let l = *frame.layout();
        let layout = MosaicLayout::of_frame(l.format, l.width, l.height)?;
        let mut sites = Vec::with_capacity(layout.sites());
        match l.format {
            PixelFormat::Bayer8 { .. } => {
                for y in 0..l.height {
                    sites.extend(
                        frame
                            .row(0, y)
                            .iter()
                            .map(|&b| S::saturating_from(b.into())),
                    );
                }
            }
            _ if S::BITS < 16 => {
                return Err(Error::invalid_argument(format!(
                    "a frame of 16-bit words doesn't fit {}-bit sites",
                    S::BITS
                )));
            }
            _ => {
                for y in 0..l.height {
                    let words = frame.row(0, y).as_chunks::<2>().0;
                    sites.extend(
                        words
                            .iter()
                            .map(|&b| S::saturating_from(u16::from_le_bytes(b).into())),
                    );
                }
            }
        }
        Self::new(layout, sites)
    }

    /// Its shape.
    pub fn layout(&self) -> &MosaicLayout {
        &self.layout
    }

    /// Its sites, as an image of one channel.
    pub fn sites(&self) -> &Image<S> {
        &self.sites
    }

    /// Its sites, taken.
    pub fn into_sites(self) -> Image<S> {
        self.sites
    }

    /// It, to read.
    pub fn view(&self) -> MosaicRef<'_, S> {
        MosaicRef {
            layout: self.layout,
            sites: self.sites.view(),
        }
    }

    /// It, as rows of sites to write.
    pub fn sites_mut(&mut self) -> ImageMut<'_, S> {
        self.sites.view_mut()
    }

    pub(crate) fn from_parts(layout: MosaicLayout, sites: Image<S>) -> Self {
        debug_assert_eq!(
            (sites.width(), sites.height(), sites.channels()),
            (layout.width, layout.height, 1)
        );
        Self { layout, sites }
    }
}

/// Two mosaics are equal when they have the same layout and sites, whatever their strides.
impl<S: Integer> PartialEq for Mosaic<S> {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout && self.sites == other.sites
    }
}

impl<S: Integer> fmt::Debug for Mosaic<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_mosaic(f, "Mosaic", &self.layout, self.sites.stride(), S::NAME)
    }
}

/// The shape of `layout`'s sites, `samples` of them on rows `stride` apart, checked.
fn mosaic_shape(layout: &MosaicLayout, stride: usize, samples: usize) -> Result<Shape> {
    Shape::checked(layout.width, layout.height, 1, stride, samples, Of::Mosaic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use tetera_core::ErrorKind;
    use tetera_core::frame::{FrameLayout, FramePool, HostAllocator};

    fn layout(width: u32, height: u32) -> MosaicLayout {
        MosaicLayout {
            width,
            height,
            pattern: BayerPattern::Rggb,
            significant_bits: 12,
        }
    }

    #[test]
    fn a_mosaic_checks_its_sites_and_bits() {
        let m = Mosaic::new(layout(3, 2), vec![0u16; 6]).unwrap();
        assert_eq!((m.layout().width, m.sites().samples().len()), (3, 6));
        let err = Mosaic::new(layout(3, 2), vec![0u16; 5]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a 3 × 2 mosaic, its rows 3 sites apart, holds 6 sites, not 5"
        );
        for bits in [0, 17] {
            let bad = MosaicLayout {
                significant_bits: bits,
                ..layout(3, 2)
            };
            let err = Mosaic::new(bad, vec![0u16; 6]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{bits} bits");
        }
        let err = Mosaic::new(layout(3, 2), vec![0u8; 6]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a mosaic of 8-bit sites has 1 to 8 significant bits, not 12"
        );
        for bits in [1, 16] {
            let ok = MosaicLayout {
                significant_bits: bits,
                ..layout(3, 2)
            };
            assert!(Mosaic::new(ok, vec![0u16; 6]).is_ok(), "{bits} bits");
        }
        let padded = Mosaic::with_stride(layout(3, 2), 4, vec![1u16, 2, 3, 0, 4, 5, 6]).unwrap();
        assert_eq!(
            padded,
            Mosaic::new(layout(3, 2), vec![1, 2, 3, 4, 5, 6]).unwrap()
        );
        assert_eq!(padded.view().stride(), 4);
        assert!(format!("{padded:?}").contains("3 × 2 Rggb, 12 bits in u16, stride 4"));
        assert_eq!(
            Mosaic::<u8>::zeroed(MosaicLayout {
                significant_bits: 8,
                ..layout(2, 2)
            })
            .unwrap()
            .sites()
            .samples(),
            [0; 4]
        );
        assert!(
            Mosaic::<u8>::zeroed(layout(2, 2)).is_err(),
            "12 bits in bytes"
        );
    }

    #[test]
    fn the_full_scale_tiles_and_colours_follow_the_layout() {
        assert_eq!(layout(5, 3).max(), 4_095);
        assert_eq!(
            layout(5, 3).tiles(),
            2,
            "an odd column and row have no tiles"
        );
        assert_eq!(layout(5, 3).sites(), 15);
        let eight = MosaicLayout {
            significant_bits: 8,
            ..layout(4, 4)
        };
        assert_eq!(eight.max(), 255);
        assert_eq!(layout(4, 4).channel_at(1, 1), Channel::Blue);
        assert_eq!(
            [
                Channel::Red,
                Channel::GreenOnRed,
                Channel::GreenOnBlue,
                Channel::Blue
            ]
            .map(colour),
            [0, 1, 1, 2]
        );
    }

    #[test]
    fn sites_beyond_the_edges_mirror_without_repeating_them() {
        // 0 1 2 / 3 4 5 / 6 7 8
        let m = Mosaic::new(layout(3, 3), (0..9u16).collect()).unwrap();
        let m = m.view();
        assert_eq!(m.mirrored(-1, 0), 1, "−1 reads 1");
        assert_eq!(m.mirrored(-2, 0), 2);
        assert_eq!(m.mirrored(3, 0), 1, "width reads width − 2");
        assert_eq!(m.mirrored(4, 0), 0);
        assert_eq!(m.mirrored(1, -1), 4);
        assert_eq!(m.mirrored(1, 3), 4);
        assert_eq!(m.mirrored(-1, -1), 4);
        assert_eq!(m.mirrored(2, 2), 8, "inside, itself");
        assert_eq!(
            (m.site(2, 2), m.site(3, 0), m.site(0, 3)),
            (Some(8), None, None)
        );
        for (i, n) in [
            (-1, 2),
            (2, 2),
            (5, 7),
            (7, 7),
            (8, 7),
            (-2, 7),
            (12, 7),
            (-6, 7),
        ] {
            let j = mirror(i, n);
            assert!((0..n).contains(&j), "{i} in {n} → {j}");
            assert_eq!(i.rem_euclid(2), j.rem_euclid(2), "the colour is kept");
        }
    }

    #[test]
    fn a_crop_moves_the_pattern_and_shares_the_rows() {
        let m = Mosaic::new(layout(4, 3), (0..12u16).collect()).unwrap();
        let c = m.view().crop(Rect::new(1, 1, 3, 2)).unwrap();
        assert_eq!(
            c.layout().pattern,
            BayerPattern::Bggr,
            "RGGB from (1, 1) starts on blue"
        );
        assert_eq!((c.layout().width, c.layout().height), (3, 2));
        assert_eq!(c.stride(), 4, "the whole mosaic's");
        assert_eq!(c.to_mosaic().sites().samples(), [5, 6, 7, 9, 10, 11]);
        for (x, y, pattern) in [
            (2, 0, BayerPattern::Rggb),
            (1, 0, BayerPattern::Grbg),
            (0, 1, BayerPattern::Gbrg),
        ] {
            assert_eq!(
                m.view()
                    .crop(Rect::new(x, y, 1, 1))
                    .unwrap()
                    .layout()
                    .pattern,
                pattern
            );
        }
        for roi in [
            Rect::new(0, 0, 5, 1),
            Rect::new(3, 2, 2, 1),
            Rect::new(0, 0, 0, 3),
        ] {
            assert!(m.view().crop(roi).is_err(), "{roi:?}");
        }
        let err = m.view().crop(Rect::new(0, 0, 4, 4)).unwrap_err();
        assert!(
            err.to_string().ends_with("isn't inside the 4 × 3 mosaic"),
            "{err}"
        );
        assert!(format!("{c:?}").starts_with("MosaicRef(3 × 2 Bggr"));
    }

    #[test]
    fn a_raw_frame_becomes_a_mosaic() {
        let format = PixelFormat::bayer16(BayerPattern::Gbrg, 12).unwrap();
        let pool =
            FramePool::new(FrameLayout::new(format, 5, 3).unwrap(), 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        for y in 0..3 {
            for x in 0..5 {
                frame.set_sample_u16(x, y, (y * 10 + x) as u16);
            }
        }
        let frame = frame.freeze();
        let m = Mosaic::<u16>::from_frame(&frame).unwrap();
        assert_eq!(
            *m.layout(),
            MosaicLayout {
                pattern: BayerPattern::Gbrg,
                ..layout(5, 3)
            }
        );
        assert_eq!(&m.sites().samples()[..7], [0, 1, 2, 3, 4, 10, 11]);
        assert_eq!(m.sites().samples()[14], 24);
        let err = Mosaic::<u8>::from_frame(&frame).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a frame of 16-bit words doesn't fit 8-bit sites"
        );

        let eight = FrameLayout::new(
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Bggr,
            },
            2,
            2,
        )
        .unwrap();
        let pool = FramePool::new(eight, 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        frame.row_mut(0, 1).copy_from_slice(&[200, 255]);
        let frame = frame.freeze();
        let wide = Mosaic::<u16>::from_frame(&frame).unwrap();
        assert_eq!(
            (wide.layout().significant_bits, wide.layout().pattern),
            (8, BayerPattern::Bggr)
        );
        assert_eq!(wide.sites().samples(), [0, 0, 200, 255]);
        let bytes = Mosaic::<u8>::from_frame(&frame).unwrap();
        assert_eq!(bytes.into_sites().into_samples(), [0, 0, 200, 255]);

        let mono = FrameLayout::new(PixelFormat::mono16(16).unwrap(), 2, 2).unwrap();
        let pool = FramePool::new(mono, 1, &HostAllocator).unwrap();
        let err = Mosaic::<u16>::from_frame(&pool.take().unwrap().freeze()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a Mono16 { significant_bits: 16 } frame isn't a Bayer mosaic"
        );
    }

    #[test]
    fn binned_layouts_keep_their_pattern_and_grow_their_bits_for_a_sum() {
        let l = layout(13, 9);
        let two = l.binned(2, BinMode::Sum).unwrap();
        assert_eq!((two.width, two.height, two.significant_bits), (6, 4, 14));
        let four = l.binned(4, BinMode::Mean).unwrap();
        assert_eq!((four.width, four.height, four.significant_bits), (2, 2, 12));
        assert_eq!(l.binned(3, BinMode::Sum).unwrap().significant_bits, 16);
        assert_eq!(
            l.binned(1, BinMode::Sum).unwrap(),
            MosaicLayout {
                width: 12,
                height: 8,
                ..l
            }
        );
        for factor in [0, 5] {
            assert!(l.binned(factor, BinMode::Mean).is_err(), "{factor}");
        }
        assert_eq!(
            layout(8, 8)
                .binned(4, BinMode::Sum)
                .unwrap()
                .significant_bits,
            16
        );
        let thirteen = MosaicLayout {
            significant_bits: 13,
            ..layout(8, 8)
        };
        assert_eq!(
            thirteen.binned(2, BinMode::Sum).unwrap().significant_bits,
            15
        );
        let err = thirteen.binned(3, BinMode::Sum).unwrap_err();
        assert_eq!(
            err.to_string(),
            "sums of 3 × 3 sites of 13 bits need 17: bin by the mean"
        );
        assert_eq!(
            thirteen.binned(4, BinMode::Mean).unwrap().significant_bits,
            13
        );
    }

    proptest! {
        #[test]
        fn mirroring_stays_inside_and_keeps_each_sites_colour(
            n in 2i32..40, beyond in 0i32..=2, before in any::<bool>(),
        ) {
            // Up to Malvar–He–Cutler's reach beyond either edge, of a row it can demosaic.
            prop_assume!(beyond < n);
            let i = if before { -beyond } else { n - 1 + beyond };
            let j = mirror(i, n);
            prop_assert!((0..n).contains(&j), "{} of {} mirrors to {}", i, n, j);
            prop_assert_eq!(i.rem_euclid(2), j.rem_euclid(2), "a site of the same colour");
            prop_assert_eq!(mirror(j, n), j, "inside, it stays");
        }

        #[test]
        fn a_crop_sees_each_site_and_its_colour_as_the_whole_mosaic_does(
            w in 1u32..12, h in 1u32..12, x in 0u32..12, y in 0u32..12, cw in 0u32..12,
            ch in 0u32..12, pattern in 0usize..4,
        ) {
            let (x, y) = (x % w, y % h);
            let (cw, ch) = (1 + cw % (w - x), 1 + ch % (h - y));
            let pattern = [
                BayerPattern::Rggb,
                BayerPattern::Grbg,
                BayerPattern::Gbrg,
                BayerPattern::Bggr,
            ][pattern];
            let layout = MosaicLayout { pattern, ..layout(w, h) };
            let whole = Mosaic::new(layout, (0..w * h).map(|v| v as u16).collect()).unwrap();
            let crop = whole.view().crop(Rect::new(x, y, cw, ch)).unwrap();
            for cy in 0..ch {
                for cx in 0..cw {
                    prop_assert_eq!(crop.site(cx, cy), whole.view().site(x + cx, y + cy));
                    prop_assert_eq!(
                        crop.layout().channel_at(cx, cy),
                        layout.channel_at(x + cx, y + cy)
                    );
                }
            }
        }
    }
}
