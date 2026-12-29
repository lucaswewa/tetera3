//! A field's L\*u\*v\* statistics, and the two detectors' coverage (ADR-0043, 17).
//!
//! Ported from microscope's `crates/microscope-core/src/background.rs` (P27): its
//! statistics, its floor, its grid's cells, and its two coverages, with their tests. What
//! changed: the image is a binned raw frame divided by its white, not an sRGB JPEG, and a
//! grey camera's image varies in L\* alone.

use super::field::Binned;
use super::luv::{lightness, luv};

/// The least deviation a background's channel is given, so that a very clean background
/// doesn't make faint noise look like sample.
pub const DEVIATION_FLOOR: f64 = 0.5;

/// The side of the grid that texture is compared over, in cells.
pub const GRID: usize = 8;

/// Less than this, a deviation is none: the channel doesn't vary.
const BLANK: f64 = 1e-9;

/// An image's colours in L\*u\*v\*: three values a pixel, by rows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Image {
    /// Pixels across.
    pub width: usize,
    /// Pixels down.
    pub height: usize,
    /// L\*, u\* and v\* of each pixel, by rows.
    pub values: Vec<[f64; 3]>,
}

impl Image {
    /// `binned`, each channel divided by `white`'s and converted; a grey frame's, when
    /// `grey`, has u\* and v\* of 0, as a grey camera sees no colour.
    pub(crate) fn of(binned: &Binned, white: [f64; 3], grey: bool) -> Image {
        let values = (binned.values.iter())
            .map(|p| {
                let rgb: [f64; 3] = std::array::from_fn(|c| p[c] / white[c]);
                if grey {
                    [lightness(rgb[1]), 0.0, 0.0]
                } else {
                    luv(rgb)
                }
            })
            .collect();
        Image {
            width: binned.width,
            height: binned.height,
            values,
        }
    }
}

/// Each channel's mean and standard deviation over `values`: the population's, as
/// microscope's.
pub(crate) fn statistics(values: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let n = values.len().max(1) as f64;
    let means: [f64; 3] = std::array::from_fn(|c| values.iter().map(|p| p[c]).sum::<f64>() / n);
    let deviations = std::array::from_fn(|c| {
        let squares: f64 = values.iter().map(|p| (p[c] - means[c]).powi(2)).sum();
        (squares / n).sqrt()
    });
    (means, deviations)
}

/// `deviations` raised to [`DEVIATION_FLOOR`], unless a channel doesn't vary: `None`, a blank
/// image. A grey image's, when `grey`, needs L\* alone to vary, and its u\* and v\* are given
/// the floor.
pub(crate) fn floor(deviations: [f64; 3], grey: bool) -> Option<[f64; 3]> {
    let varies = if grey {
        &deviations[..1]
    } else {
        &deviations[..]
    };
    if varies.iter().any(|d| d.is_nan() || *d < BLANK) {
        return None;
    }
    Some(deviations.map(|d| d.max(DEVIATION_FLOOR)))
}

/// Each channel's mean and standard deviation in each cell of a [`GRID`] × [`GRID`] grid
/// over `image`, by rows. Cells are whole pixels; any left over at the right and the
/// bottom are left out.
pub(crate) fn cells(image: &Image) -> Vec<([f64; 3], [f64; 3])> {
    let (h, w) = (image.height / GRID, image.width / GRID);
    let mut cells = Vec::with_capacity(GRID * GRID);
    let mut cell = Vec::with_capacity(w * h);
    for row in 0..GRID {
        for col in 0..GRID {
            cell.clear();
            for y in row * h..(row + 1) * h {
                let start = y * image.width + col * w;
                cell.extend_from_slice(&image.values[start..start + w]);
            }
            cells.push(statistics(&cell));
        }
    }
    cells
}

/// The median, over `deviations`, the cells', of each channel: at least
/// [`DEVIATION_FLOOR`] where the channel varies in any cell, and 0, blank, where it varies
/// in none.
pub(crate) fn medians(deviations: &[[f64; 3]]) -> [f64; 3] {
    std::array::from_fn(|c| {
        let mut channel: Vec<f64> = deviations.iter().map(|cell| cell[c]).collect();
        channel.sort_by(f64::total_cmp);
        match channel.last() {
            Some(most) if *most >= BLANK => channel[channel.len() / 2].max(DEVIATION_FLOOR),
            _ => 0.0,
        }
    })
}

/// The colour detector's coverage: the percentage of `image`'s pixels that aren't
/// background, whose u\* or v\* is `tolerance` deviations or more from the background's
/// `means`.
pub(crate) fn colour_coverage(
    image: &Image,
    means: [f64; 3],
    deviations: [f64; 3],
    tolerance: f64,
) -> f64 {
    let background =
        |p: &&[f64; 3]| (1..3).all(|c| (p[c] - means[c]).abs() < tolerance * deviations[c]);
    let n = image.values.len().max(1) as f64;
    100.0 * (1.0 - image.values.iter().filter(background).count() as f64 / n)
}

/// The texture detector's coverage: the percentage of the grid's cells that hold sample,
/// where any channel's deviation is more than `tolerance` times the background's `texture`.
pub(crate) fn texture_coverage(image: &Image, texture: [f64; 3], tolerance: f64) -> f64 {
    let cells = cells(image);
    let sample = (cells.iter())
        .filter(|(_, deviations)| (0..3).any(|c| deviations[c] > tolerance * texture[c]))
        .count();
    100.0 * sample as f64 / cells.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sRGB's decoding, so that the ported tests keep microscope's images.
    fn srgb(level: u8) -> f64 {
        let c = f64::from(level) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    /// A 64 × 64 image: `pixel(x, y)`, in sRGB, for each pixel.
    fn image(pixel: impl Fn(usize, usize) -> [u8; 3]) -> Image {
        let values = (0..64 * 64)
            .map(|i| luv(pixel(i % 64, i / 64).map(srgb)))
            .collect();
        Image {
            width: 64,
            height: 64,
            values,
        }
    }

    /// The empty slide: near-white, with a little noise.
    fn slide(x: usize, y: usize) -> [u8; 3] {
        let noise = ((x * 7 + y * 13) % 5) as u8;
        [244 + noise, 242 + noise, 238 + noise]
    }

    fn colour(background: &Image) -> ([f64; 3], [f64; 3]) {
        let (means, deviations) = statistics(&background.values);
        (means, floor(deviations, false).expect("varies"))
    }

    fn texture(background: &Image) -> [f64; 3] {
        let deviations: Vec<[f64; 3]> = cells(background).into_iter().map(|c| c.1).collect();
        floor(medians(&deviations), false).expect("varies")
    }

    #[test]
    fn colour_coverage_is_the_share_of_pixels_off_the_backgrounds_colour() {
        let (means, deviations) = colour(&image(slide));
        assert!(deviations.iter().all(|d| *d >= DEVIATION_FLOOR));
        // The left quarter stained pink; the rest the slide, but darker, which only
        // changes L*.
        let stained = image(|x, y| match x < 16 {
            true => [220, 120, 170],
            false => slide(x, y).map(|c| c - 40),
        });
        assert_eq!(colour_coverage(&stained, means, deviations, 7.0), 25.0);
        assert_eq!(colour_coverage(&image(slide), means, deviations, 7.0), 0.0);
    }

    #[test]
    fn a_colour_off_the_backgrounds_in_u_or_in_v_alone_is_sample() {
        let (means, deviations) = colour(&image(slide));
        for channel in [1, 2] {
            // The left quarter moved ten of the background's deviations in u* or v* alone.
            let mut tinted = image(slide);
            for (i, value) in tinted.values.iter_mut().enumerate() {
                if i % 64 < 16 {
                    value[channel] += 10.0 * deviations[channel];
                }
            }
            let coverage = colour_coverage(&tinted, means, deviations, 7.0);
            assert_eq!(coverage, 25.0, "channel {channel}");
        }
    }

    #[test]
    fn texture_coverage_is_the_share_of_cells_more_varied_than_the_background() {
        let background = texture(&image(slide));
        // Coarse dark stripes in the top half's cells: 32 of the 64.
        let textured = image(|x, y| match y < 32 && x % 4 < 2 {
            true => [60, 40, 90],
            false => slide(x, y),
        });
        assert_eq!(texture_coverage(&textured, background, 7.0), 50.0);
        // A smooth change in brightness isn't texture.
        let shaded = image(|x, y| slide(x, y).map(|c| c - (x / 8) as u8));
        assert_eq!(texture_coverage(&shaded, background, 7.0), 0.0);
        // Texture in any one channel counts: here v* alone, in the left half.
        let mut tinted = image(slide);
        for (i, value) in tinted.values.iter_mut().enumerate() {
            if i % 64 < 32 {
                value[2] += if i % 2 == 0 { 20.0 } else { -20.0 };
            }
        }
        assert_eq!(texture_coverage(&tinted, background, 7.0), 50.0);
    }

    #[test]
    fn a_blank_image_cant_be_a_background() {
        let blank = image(|_, _| [200; 3]);
        let (_, deviations) = statistics(&blank.values);
        assert_eq!(floor(deviations, false), None);
        let cell_deviations: Vec<[f64; 3]> = cells(&blank).into_iter().map(|c| c.1).collect();
        assert_eq!(floor(medians(&cell_deviations), false), None);
    }

    #[test]
    fn a_grey_image_needs_only_its_lightness_to_vary() {
        let grey = Image {
            width: 64,
            height: 64,
            values: (0..64 * 64)
                .map(|i| [90.0 + (i % 3) as f64, 0.0, 0.0])
                .collect(),
        };
        let (_, deviations) = statistics(&grey.values);
        assert_eq!(floor(deviations, false), None, "u* and v* don't vary");
        let floored = floor(deviations, true).expect("L* varies");
        assert_eq!(floored[1..], [DEVIATION_FLOOR; 2]);
        let flat = [[90.0, 0.0, 0.0]; 4];
        assert_eq!(floor(statistics(&flat).1, true), None, "nor L*");
    }
}
