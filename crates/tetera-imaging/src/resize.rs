//! Resizing an image to any size: area averaging to shrink, bilinear to enlarge, axis by
//! axis. And the sizes a preview takes: [`fit`] for its viewport, and [`bin_factor`] for how
//! far its mosaic may be binned first.
//!
//! Each axis is a table, made once for a pair of sizes: for each output column (or row), the
//! first input it reads and a window of `taps` weights in 1/16384ths ([`WEIGHT_ONE`]) that
//! sum to 16,384. **Area averaging:** an output covers `input / output` inputs, and each
//! input weighs the share of it that falls inside. **Bilinear:** an output's centre, mapped
//! onto the input, falls between two inputs, which it weighs by nearness; beyond the outer
//! inputs' centres it takes the outer input. Equal sizes copy.
//!
//! **For a kernel:** output sample `c` of pixel (`x`, `y`) is, in integers,
//! `(Σₐ wy[a] × (Σ_b wx[b] × in[ys + a][xs + b][c]) + 2^27) >> 28`, with `xs` and `wx`
//! output `x`'s window across, and `ys` and `wy` output `y`'s down. The sum across holds
//! under 2^30 and fits 32 bits; the product with `wy` and the sum down need 64. As both axes'
//! weights sum to 2^14, it is rounded once, and never above the largest input. A kernel with
//! the same tables matches this to the bit.

use crate::image::{Image, ImageMut, ImageRef, Integer};
use rayon::prelude::*;
use tetera_core::{Error, Result};

/// One, in a resize's weights: they are in 1/16384ths.
pub const WEIGHT_ONE: u16 = 16_384;

/// One axis of a resize: for each output, the first input it reads, and its weights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResizeAxis {
    input: u32,
    output: u32,
    taps: u32,
    start: Vec<u32>,
    weights: Vec<u16>,
}

/// An output's weights before they are placed in a window: the first input, and a weight for
/// each input from it.
type Weights = (u32, Vec<u32>);

/// Weights in 1/16384ths that sum to 16,384 exactly: the rounding's excess or shortfall goes
/// to the largest, the first of equals.
fn normalise(weights: &mut [u32]) {
    let total: u32 = weights.iter().sum();
    let one = u32::from(WEIGHT_ONE);
    let largest = (0..weights.len()).fold(
        0,
        |best, i| {
            if weights[i] > weights[best] { i } else { best }
        },
    );
    weights[largest] = (weights[largest] + one).saturating_sub(total);
}

/// Area averaging: output `j` covers inputs `j × input / output` to `(j + 1) × input /
/// output`. In units of 1/output of an input, input `i` spans `i × output` to `(i + 1) ×
/// output`, and output `j` spans `j × input` to `(j + 1) × input`: their overlap, over
/// `input`, is the weight.
fn area(input: u32, output: u32, j: u32) -> Weights {
    let (input, output, j) = (u64::from(input), u64::from(output), u64::from(j));
    let (lo, hi) = (j * input, (j + 1) * input);
    let (first, last) = (lo / output, (hi - 1) / output);
    let mut weights: Vec<u32> = (first..=last)
        .map(|i| {
            let overlap = hi.min((i + 1) * output) - lo.max(i * output);
            ((overlap * u64::from(WEIGHT_ONE) + input / 2) / input) as u32
        })
        .collect();
    normalise(&mut weights);
    (first as u32, weights)
}

/// Bilinear: output `j`'s centre falls at input `(2j + 1) × input / (2 × output) − ½`,
/// between two inputs, each weighed by its nearness. Before the first input's centre, or after
/// the last's, it takes that input alone.
fn bilinear(input: u32, output: u32, j: u32) -> Weights {
    let (input, output, j) = (i64::from(input), i64::from(output), i64::from(j));
    let (numerator, denominator) = ((2 * j + 1) * input - output, 2 * output);
    if numerator <= 0 {
        return (0, vec![u32::from(WEIGHT_ONE)]);
    }
    let (i0, remainder) = (numerator / denominator, numerator % denominator);
    if i0 >= input - 1 {
        return ((input - 1) as u32, vec![u32::from(WEIGHT_ONE)]);
    }
    let far = ((remainder * i64::from(WEIGHT_ONE) + denominator / 2) / denominator) as u32;
    if far == 0 {
        return (i0 as u32, vec![u32::from(WEIGHT_ONE)]);
    }
    (i0 as u32, vec![u32::from(WEIGHT_ONE) - far, far])
}

impl ResizeAxis {
    /// The axis from `input` to `output` columns (or rows), both at least 1: area averaging
    /// when it shrinks, bilinear otherwise.
    pub fn new(input: u32, output: u32) -> Result<Self> {
        if input == 0 || output == 0 {
            return Err(Error::invalid_argument(format!(
                "a resize needs at least one pixel each way, not {input} to {output}"
            )));
        }
        let each: Vec<Weights> = (0..output)
            .map(|j| {
                if output < input {
                    area(input, output, j)
                } else {
                    bilinear(input, output, j)
                }
            })
            .collect();
        let taps = each
            .iter()
            .map(|(_, w)| w.len() as u32)
            .max()
            .unwrap_or(1)
            .min(input);
        let mut start = Vec::with_capacity(output as usize);
        let mut weights = vec![0u16; output as usize * taps as usize];
        for (j, (first, own)) in each.iter().enumerate() {
            // The window holds the output's own weights, moved left at the right edge.
            let window = (*first).min(input - taps);
            start.push(window);
            let offset = (first - window) as usize;
            for (k, &w) in own.iter().enumerate() {
                weights[j * taps as usize + offset + k] = w as u16;
            }
        }
        Ok(Self {
            input,
            output,
            taps,
            start,
            weights,
        })
    }

    /// Columns or rows read.
    pub fn input(&self) -> u32 {
        self.input
    }

    /// Columns or rows written.
    pub fn output(&self) -> u32 {
        self.output
    }

    /// Weights for each output: the window's length.
    pub fn taps(&self) -> u32 {
        self.taps
    }

    /// Each output's first input.
    pub fn start(&self) -> &[u32] {
        &self.start
    }

    /// Each output's `taps` weights, one output after another.
    pub fn weights(&self) -> &[u16] {
        &self.weights
    }

    /// Output `j`'s first input and weights.
    fn window(&self, j: usize) -> (usize, &[u16]) {
        let taps = self.taps as usize;
        (
            self.start[j] as usize,
            &self.weights[j * taps..(j + 1) * taps],
        )
    }
}

/// A resize from one size to another: an axis across and one down, made once for the pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resize {
    /// Across.
    pub x: ResizeAxis,
    /// Down.
    pub y: ResizeAxis,
}

impl Resize {
    /// The resize from `width × height` to `out_width × out_height`.
    pub fn new(width: u32, height: u32, out_width: u32, out_height: u32) -> Result<Self> {
        Ok(Self {
            x: ResizeAxis::new(width, out_width)?,
            y: ResizeAxis::new(height, out_height)?,
        })
    }

    /// The size it reads.
    pub fn input(&self) -> (u32, u32) {
        (self.x.input, self.y.input)
    }

    /// The size it writes.
    pub fn output(&self) -> (u32, u32) {
        (self.x.output, self.y.output)
    }

    fn check(&self, width: u32, height: u32) -> Result<()> {
        if (width, height) != self.input() {
            return Err(Error::invalid_argument(format!(
                "a resize from {} × {} can't take a {width} × {height} image",
                self.x.input, self.y.input
            )));
        }
        Ok(())
    }
}

/// `image` resized by `plan`, keeping its channels.
pub fn resize<T: Integer>(image: ImageRef<'_, T>, plan: &Resize) -> Result<Image<T>> {
    plan.check(image.width(), image.height())?;
    let (w, h) = plan.output();
    let mut out = Image::zeroed(w, h, image.channels())?;
    resize_into(image, plan, out.view_mut())?;
    Ok(out)
}

/// `image` resized by `plan` into `out`, of `plan`'s output size and `image`'s channels.
pub fn resize_into<T: Integer>(
    image: ImageRef<'_, T>,
    plan: &Resize,
    mut out: ImageMut<'_, T>,
) -> Result<()> {
    plan.check(image.width(), image.height())?;
    let (w, h) = plan.output();
    out.expect("resizing", w, h, image.channels())?;
    let c = usize::from(image.channels());
    out.par_rows().for_each(|(y, row)| {
        let (ys, wy) = plan.y.window(y as usize);
        let rows: Vec<&[T]> = (0..wy.len()).map(|a| image.row((ys + a) as u32)).collect();
        for (x, pixel) in row.chunks_mut(c).enumerate() {
            let (xs, wx) = plan.x.window(x);
            for (channel, value) in pixel.iter_mut().enumerate() {
                let mut sum = 0u64;
                for (input, &weight_y) in rows.iter().zip(wy) {
                    let across: u32 = wx
                        .iter()
                        .enumerate()
                        .map(|(b, &weight_x)| {
                            let v: u32 = input[(xs + b) * c + channel].into();
                            u32::from(weight_x) * v
                        })
                        .sum();
                    sum += u64::from(across) * u64::from(weight_y);
                }
                *value = T::saturating_from(((sum + (1 << 27)) >> 28) as u32);
            }
        }
    });
    Ok(())
}

/// The size of a preview of an image or region of `size`: its shape, as large as fits the
/// viewport scaled by `scale`, never larger than `size`, and at least 16 pixels each way.
pub fn fit(size: (u32, u32), viewport: (u32, u32), scale: f64) -> (u32, u32) {
    let (vw, vh) = (
        ((f64::from(viewport.0) * scale) as u32).max(16),
        ((f64::from(viewport.1) * scale) as u32).max(16),
    );
    let aspect = f64::from(size.0) / f64::from(size.1);
    let (w, h) = if f64::from(vw) / f64::from(vh) > aspect {
        ((f64::from(vh) * aspect).round() as u32, vh)
    } else {
        (vw, (f64::from(vw) / aspect).round() as u32)
    };
    (w.clamp(16, size.0.max(16)), h.clamp(16, size.1.max(16)))
}

/// The largest binning factor, 1 to 4, that leaves a mosaic of `size` at least `at_least`
/// each way: how far a preview may bin before it resizes.
pub fn bin_factor(size: (u32, u32), at_least: (u32, u32)) -> u32 {
    (1..=4)
        .rev()
        .find(|b| size.0 / b >= at_least.0 && size.1 / b >= at_least.1)
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Each output's weights, as they apply to each input: a dense matrix, output by input.
    fn dense(axis: &ResizeAxis) -> Vec<Vec<u32>> {
        (0..axis.output as usize)
            .map(|j| {
                let (start, weights) = axis.window(j);
                let mut row = vec![0u32; axis.input as usize];
                for (k, &w) in weights.iter().enumerate() {
                    row[start + k] += u32::from(w);
                }
                row
            })
            .collect()
    }

    fn sized(image: ImageRef<'_, u16>, w: u32, h: u32) -> Image<u16> {
        let plan = Resize::new(image.width(), image.height(), w, h).unwrap();
        resize(image, &plan).unwrap()
    }

    #[test]
    fn every_outputs_weights_sum_to_one_and_stay_inside_the_input() {
        for (input, output) in [
            (1, 1),
            (1, 7),
            (7, 1),
            (5_472, 1_920),
            (1_920, 5_472),
            (1_600, 1_280),
            (100, 33),
            (33, 100),
            (2, 3),
            (3, 2),
            (640, 640),
        ] {
            let axis = ResizeAxis::new(input, output).unwrap();
            assert_eq!(axis.start().len(), output as usize);
            assert_eq!(axis.weights().len(), (output * axis.taps()) as usize);
            assert!(axis.taps() <= input);
            for j in 0..output as usize {
                let (start, weights) = axis.window(j);
                assert!(
                    start + weights.len() <= input as usize,
                    "{input} → {output}, {j}"
                );
                let total: u32 = weights.iter().map(|&w| u32::from(w)).sum();
                assert_eq!(
                    total,
                    u32::from(WEIGHT_ONE),
                    "{input} → {output}, output {j}"
                );
            }
        }
    }

    #[test]
    fn shrinking_averages_the_area_each_output_covers() {
        // 6 to 2: each output covers three inputs, a third each.
        let axis = ResizeAxis::new(6, 2).unwrap();
        // 16,383 in all after rounding: the first of the equal weights takes the last 1/16384.
        assert_eq!(
            dense(&axis),
            [
                vec![5_462, 5_461, 5_461, 0, 0, 0],
                vec![0, 0, 0, 5_462, 5_461, 5_461]
            ]
        );
        // 3 to 2: each output covers an input and a half.
        let axis = ResizeAxis::new(3, 2).unwrap();
        assert_eq!(
            dense(&axis),
            [vec![10_923, 5_461, 0], vec![0, 5_461, 10_923]]
        );
        // 7 to 3: each output covers 2⅓ inputs. Rounded, the first output's weights sum to
        // 16,385: the largest, the first of the two equal ones, gives the 1/16384 back.
        let axis = ResizeAxis::new(7, 3).unwrap();
        assert_eq!((axis.input(), axis.output(), axis.taps()), (7, 3, 3));
        assert_eq!(
            dense(&axis),
            [
                vec![7_021, 7_022, 2_341, 0, 0, 0, 0],
                vec![0, 0, 4_681, 7_022, 4_681, 0, 0],
                vec![0, 0, 0, 0, 2_341, 7_021, 7_022],
            ]
        );
        // 4 to 1: all four, a quarter each; the window is the whole input.
        assert_eq!(dense(&ResizeAxis::new(4, 1).unwrap()), [vec![4_096; 4]]);
    }

    #[test]
    fn enlarging_weighs_the_two_nearest_by_nearness() {
        // 2 to 4: centres at input −¼ (the edge), ¼, ¾ and 1¼ (the edge).
        let axis = ResizeAxis::new(2, 4).unwrap();
        assert_eq!(
            dense(&axis),
            [
                vec![16_384, 0],
                vec![12_288, 4_096],
                vec![4_096, 12_288],
                vec![0, 16_384]
            ]
        );
        // 3 to 5: the second output's centre falls 0.4 past the first input: 6,553.6 of
        // 16,384 for the second, which rounds to the nearest, 6,554.
        assert_eq!(
            dense(&ResizeAxis::new(3, 5).unwrap()),
            [
                vec![16_384, 0, 0],
                vec![9_830, 6_554, 0],
                vec![0, 16_384, 0],
                vec![0, 6_554, 9_830],
                vec![0, 0, 16_384],
            ]
        );
        // Equal sizes copy.
        let same = ResizeAxis::new(5, 5).unwrap();
        for (j, row) in dense(&same).iter().enumerate() {
            assert_eq!(row[j], 16_384, "output {j}");
        }
        assert_eq!(same.taps(), 1, "every output falls on an input");
        // One input fills every output.
        assert_eq!(
            dense(&ResizeAxis::new(1, 3).unwrap()),
            vec![vec![16_384]; 3]
        );
    }

    #[test]
    fn a_flat_image_stays_flat_and_a_ramp_stays_a_ramp() {
        let flat = Image::new(37, 23, 3, [1_000u16, 2_000, 3_000].repeat(37 * 23)).unwrap();
        for (w, h) in [(10, 7), (80, 50), (37, 23), (1, 1)] {
            let out = sized(flat.view(), w, h);
            assert!(
                out.samples().chunks(3).all(|p| p == [1_000, 2_000, 3_000]),
                "{w} × {h}"
            );
        }
        // A ramp along x: halving averages neighbouring pairs, exactly.
        let ramp = Image::new(8, 1, 1, (0..8u16).map(|x| 100 * x).collect()).unwrap();
        assert_eq!(sized(ramp.view(), 4, 1).samples(), [50, 250, 450, 650]);
        let double = sized(ramp.view(), 16, 1);
        // Between the edges, each output falls a quarter from an input: 25 on either side.
        assert_eq!(
            &double.samples()[1..15],
            [
                25, 75, 125, 175, 225, 275, 325, 375, 425, 475, 525, 575, 625, 675
            ]
        );
        let edges = (double.samples()[0], double.samples()[15]);
        assert_eq!(edges, (0, 700), "the edges are kept");
        assert_eq!(sized(ramp.view(), 8, 1), ramp);
        // A quarter each of 1, 2, 3 and 4 is 2.5, which rounds up.
        let four = Image::new(4, 1, 1, vec![1u16, 2, 3, 4]).unwrap();
        assert_eq!(sized(four.view(), 1, 1).samples(), [3]);
    }

    #[test]
    fn each_channel_is_resized_from_its_own_values_on_every_row() {
        // 4 × 2 of two channels, the second ten times the first, to 2 × 1: each output
        // averages a 2 × 2 block of its own channel.
        let values: Vec<u16> = (0..8u16).flat_map(|v| [v, 10 * v]).collect();
        let image = Image::new(4, 2, 2, values).unwrap();
        let out = sized(image.view(), 2, 1);
        // The first block holds 0, 1, 4 and 5: their mean, 2.5, rounds up to 3; the second's
        // channel, 25, is exact.
        assert_eq!(out.samples(), [3, 25, 5, 45]);
        assert_eq!((out.width(), out.height(), out.channels()), (2, 1, 2));
    }

    #[test]
    fn the_brightest_value_survives_rounding() {
        let white = Image::new(5, 3, 1, vec![u16::MAX; 15]).unwrap();
        for (w, h) in [(2, 2), (9, 4), (5, 3)] {
            let out = sized(white.view(), w, h);
            assert!(out.samples().iter().all(|&v| v == u16::MAX), "{w} × {h}");
        }
        let bytes = Image::new(5, 3, 3, vec![255u8; 45]).unwrap();
        let plan = Resize::new(5, 3, 3, 7).unwrap();
        assert!(
            resize(bytes.view(), &plan)
                .unwrap()
                .samples()
                .iter()
                .all(|&v| v == 255)
        );
    }

    #[test]
    fn padded_rows_in_and_out_give_what_packed_ones_do() {
        let image = crate::pattern::test_pattern(23, 11, 12);
        let stride = 23 * 3 + 4;
        let mut samples = vec![4_095u16; stride * 11];
        for (y, row) in image.rows().enumerate() {
            samples[y * stride..y * stride + row.len()].copy_from_slice(row);
        }
        let wide = ImageRef::new(23, 11, 3, stride, &samples).unwrap();
        for (w, h) in [(9, 5), (40, 30), (23, 11)] {
            let plan = Resize::new(23, 11, w, h).unwrap();
            let expected = resize(image.view(), &plan).unwrap();
            assert_eq!(resize(wide, &plan).unwrap(), expected, "{w} × {h}");
            let out_stride = w as usize * 3 + 2;
            let mut out = vec![9u16; out_stride * h as usize];
            let view = ImageMut::new(w, h, 3, out_stride, &mut out).unwrap();
            resize_into(wide, &plan, view).unwrap();
            assert!(
                out.chunks(out_stride)
                    .all(|row| row[out_stride - 2..] == [9, 9])
            );
            assert_eq!(
                Image::with_stride(w, h, 3, out_stride, out).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn sizes_that_dont_fit_are_refused() {
        let err = ResizeAxis::new(0, 4).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a resize needs at least one pixel each way, not 0 to 4"
        );
        assert!(ResizeAxis::new(4, 0).is_err());
        let image = Image::new(4, 4, 1, vec![0u16; 16]).unwrap();
        let err = resize(image.view(), &Resize::new(4, 5, 2, 2).unwrap()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a resize from 4 × 5 can't take a 4 × 4 image"
        );
        assert!(resize(image.view(), &Resize::new(5, 4, 2, 2).unwrap()).is_err());
        let plan = Resize::new(4, 4, 2, 2).unwrap();
        assert_eq!((plan.input(), plan.output()), ((4, 4), (2, 2)));
        let mut wrong = Image::<u16>::zeroed(2, 2, 3).unwrap();
        let err = resize_into(image.view(), &plan, wrong.view_mut()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "resizing writes 2 × 2 of 1 channel, not 2 × 2 of 3 channels"
        );
    }

    #[test]
    fn a_preview_keeps_the_frames_shape_within_its_viewport_and_bins_down_to_it() {
        // From Tetera's preview: the region's shape, at most the viewport.
        assert_eq!(fit((2_736, 1_824), (1_920, 1_280), 1.0), (1_920, 1_280));
        assert_eq!(fit((2_736, 1_824), (1_920, 1_920), 1.0), (1_920, 1_280));
        assert_eq!(fit((2_736, 1_824), (800, 400), 1.0), (600, 400));
        assert_eq!(fit((2_736, 1_824), (1_920, 1_280), 0.5), (960, 640));
        assert_eq!(
            fit((100, 50), (1_920, 1_280), 1.0),
            (100, 50),
            "never larger"
        );
        assert_eq!(
            fit((5_000, 10), (64, 64), 1.0),
            (64, 16),
            "at least 16 each way"
        );
        assert_eq!(
            fit((2_736, 1_824), (1_920, 1_000), 0.5),
            (750, 500),
            "the height binds"
        );
        assert_eq!(fit((0, 0), (640, 480), 1.0), (16, 16), "nothing to show");
        assert_eq!(bin_factor((2_736, 1_824), (1_920, 1_280)), 1);
        assert_eq!(bin_factor((2_736, 1_824), (640, 427)), 4);
        assert_eq!(bin_factor((2_736, 1_824), (960, 640)), 2);
        assert_eq!(bin_factor((5_472, 3_648), (1_920, 1_280)), 2);
        // Each way on its own: a width that would bin by 4, a height that won't.
        assert_eq!(bin_factor((2_000, 1_000), (500, 900)), 1);
        assert_eq!(bin_factor((1_000, 2_000), (900, 500)), 1);
        // The sim camera's default frame in a 1,280 × 720 viewport.
        let size = fit((1_600, 1_200), (1_280, 720), 1.0);
        assert_eq!(size, (960, 720));
        assert_eq!(bin_factor((1_600, 1_200), size), 1);
        assert_eq!(
            bin_factor((1_600, 1_200), fit((1_600, 1_200), (640, 360), 1.0)),
            3
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn a_resize_stays_within_its_inputs_range_and_keeps_a_flat_image(
            w in 1u32..40, h in 1u32..30, ow in 1u32..60, oh in 1u32..45,
            seed in any::<u64>(), level in any::<u16>(),
        ) {
            let mut state = seed | 1;
            let image = Image::from_fn(w, h, 1, |_, _, _| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % 65_536) as u16
            }).unwrap();
            let plan = Resize::new(w, h, ow, oh).unwrap();
            let out = resize(image.view(), &plan).unwrap();
            let (lo, hi) = image.samples().iter().fold((u16::MAX, 0), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            prop_assert!(out.samples().iter().all(|&v| (lo..=hi).contains(&v)));
            let flat = Image::filled(w, h, 2, level).unwrap();
            prop_assert!(resize(flat.view(), &plan).unwrap().samples().iter().all(|&v| v == level));
        }

        #[test]
        fn halving_by_area_is_the_mean_of_each_two_by_two_block(
            w in 1u32..20, h in 1u32..20, seed in any::<u64>(),
        ) {
            let mut state = seed | 1;
            let image = Image::from_fn(2 * w, 2 * h, 1, |_, _, _| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % 4_096) as u16
            }).unwrap();
            let out = resize(image.view(), &Resize::new(2 * w, 2 * h, w, h).unwrap()).unwrap();
            for y in 0..h {
                for x in 0..w {
                    let at = |dx, dy| u32::from(image.pixel(2 * x + dx, 2 * y + dy).unwrap()[0]);
                    let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                    prop_assert_eq!(u32::from(out.pixel(x, y).unwrap()[0]), (sum + 2) / 4);
                }
            }
        }
    }
}
