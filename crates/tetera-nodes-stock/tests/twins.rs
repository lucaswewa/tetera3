//! `tetera-compute`'s stock kernels against their twins in `tetera-imaging`, bit for bit, on a
//! CUDA device (`TETERA_CUDA=1`): every pattern, both kinds of site, packed and padded rows,
//! odd sizes and the simulated camera's full frame. And each kernel built broken on purpose,
//! its fault caught by the same comparison.

use tetera_compute::kernels::stock::{
    Axis, DisplayTables, Method, ResizeTables, Rows, Stock, Word,
};
use tetera_compute::twin::{Tolerance, Twin, compare};
use tetera_compute::{CudaBackend, cuda_or_skip};
use tetera_ext_api::core::frame::BayerPattern;
use tetera_imaging::{
    BinMode, Curve, Demosaic, DisplayTransform, ImageRef, Integer, Levels, MosaicLayout, MosaicRef,
    Resize, ResizeAxis,
};

const PATTERNS: [BayerPattern; 4] = [
    BayerPattern::Rggb,
    BayerPattern::Grbg,
    BayerPattern::Gbrg,
    BayerPattern::Bggr,
];

/// The simulated camera's full frame, by default: 1,600 × 1,200 sites of 12 bits.
const FULL_FRAME: (u32, u32) = (1_600, 1_200);

/// A sequence of numbers that looks random, and is the same every run.
struct Noise(u64);

impl Noise {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

/// `height` rows of `width × channels` samples of `bits` bits, `stride` apart, the padding
/// at the largest value a sample holds, so that a kernel that read it would show. One sample
/// in eight is black and one in eight full scale, to reach the clamps.
fn samples<T: Integer>(width: u32, height: u32, channels: u32, stride: usize, bits: u8) -> Vec<T> {
    let mut noise = Noise::new(u64::from(width) << 32 | u64::from(height) << 8 | u64::from(bits));
    let full = (1u32 << bits) - 1;
    let row = (width * channels) as usize;
    let mut out = vec![T::MAX; stride * (height as usize - 1) + row];
    for y in 0..height as usize {
        for v in &mut out[y * stride..y * stride + row] {
            let n = noise.next();
            *v = T::saturating_from(match n % 8 {
                0 => 0,
                1 => full,
                _ => (n >> 3) & full,
            });
        }
    }
    out
}

/// Whether two results are the same, bit for bit.
fn agree<T: Twin>(cpu: &[T], gpu: &[T]) -> Result<(), String> {
    let comparison = compare(cpu, gpu, Tolerance::EXACT).map_err(|e| e.to_string())?;
    comparison.check().map(drop).map_err(|e| e.to_string())
}

/// Checks two results are the same, bit for bit.
fn same<T: Twin>(cpu: &[T], gpu: &[T], what: &str) {
    if let Err(e) = agree(cpu, gpu) {
        panic!("{what}: {e}");
    }
}

/// The mosaic of `width × height` sites of `bits` bits, of `pattern`, its rows `stride`
/// apart: its sites, and its layout.
fn mosaic<S: Integer>(
    width: u32,
    height: u32,
    pattern: BayerPattern,
    bits: u8,
    stride: usize,
) -> (Vec<S>, MosaicLayout) {
    let layout = MosaicLayout {
        width,
        height,
        pattern,
        significant_bits: bits,
    };
    (samples(width, height, 1, stride, bits), layout)
}

/// Demosaicing on the CPU and by `stock`, of the same mosaic.
fn demosaiced<S: Word + Integer>(
    stock: Stock<'_>,
    (width, height): (u32, u32),
    pattern: BayerPattern,
    bits: u8,
    stride: usize,
    method: Demosaic,
) -> (Vec<u16>, Vec<u16>) {
    let (sites, layout) = mosaic::<S>(width, height, pattern, bits, stride);
    let view = MosaicRef::new(layout, stride, &sites).unwrap();
    let cpu: tetera_imaging::Image<u16> = tetera_imaging::demosaic(view, method).unwrap();
    let gpu = stock.gpu();
    let buffer = gpu.upload(&sites).unwrap();
    let rows = Rows::new(&buffer, width, height, 1, stride).unwrap();
    let method = match method {
        Demosaic::Bilinear => Method::Bilinear,
        Demosaic::MalvarHeCutler => Method::MalvarHeCutler,
    };
    let out = stock.demosaic(rows, pattern, bits, method).unwrap();
    (cpu.samples().to_vec(), gpu.download(&out).unwrap())
}

#[test]
fn demosaicing_agrees_with_its_twin_for_every_pattern_size_and_site() {
    let gpu = cuda_or_skip!();
    for method in Demosaic::ALL {
        let min = method.min_size();
        for pattern in PATTERNS {
            for size in [(min, min), (min, 7), (5, 4), (33, 18), (64, 48), (67, 45)] {
                for pad in [0, 5] {
                    let stride = size.0 as usize + pad;
                    let what = format!("{method:?} {pattern:?} {size:?}, {pad} padding");
                    for bits in [12, 16] {
                        let (cpu, on_gpu) =
                            demosaiced::<u16>(gpu.stock(), size, pattern, bits, stride, method);
                        same(&cpu, &on_gpu, &format!("{what}, {bits} bits of words"));
                    }
                    let (cpu, on_gpu) =
                        demosaiced::<u8>(gpu.stock(), size, pattern, 8, stride, method);
                    same(&cpu, &on_gpu, &format!("{what}, bytes"));
                }
            }
        }
    }
}

#[test]
fn demosaicing_the_simulated_cameras_full_frame_agrees_with_its_twin() {
    let gpu = cuda_or_skip!();
    for method in Demosaic::ALL {
        let (cpu, on_gpu) = demosaiced::<u16>(
            gpu.stock(),
            FULL_FRAME,
            BayerPattern::Rggb,
            12,
            FULL_FRAME.0 as usize,
            method,
        );
        same(&cpu, &on_gpu, &format!("{method:?} on the full frame"));
    }
}

/// Binning on the CPU and by `stock`, of the same mosaic.
fn binned<S: Word + Integer>(
    stock: Stock<'_>,
    (width, height): (u32, u32),
    bits: u8,
    stride: usize,
    factor: u32,
    mode: BinMode,
) -> (Vec<S>, Vec<S>) {
    let (sites, layout) = mosaic::<S>(width, height, BayerPattern::Grbg, bits, stride);
    let view = MosaicRef::new(layout, stride, &sites).unwrap();
    let cpu = tetera_imaging::bin(view, factor, mode).unwrap();
    let gpu = stock.gpu();
    let buffer = gpu.upload(&sites).unwrap();
    let rows = Rows::new(&buffer, width, height, 1, stride).unwrap();
    let (out, size) = stock.bin(rows, factor, mode == BinMode::Mean).unwrap();
    assert_eq!(size, (cpu.layout().width, cpu.layout().height));
    (cpu.sites().samples().to_vec(), gpu.download(&out).unwrap())
}

#[test]
fn binning_agrees_with_its_twin_for_every_factor_and_mode() {
    let gpu = cuda_or_skip!();
    for factor in 1..=4 {
        for size in [(16, 16), (37, 29), (64, 48), FULL_FRAME] {
            for pad in [0, 3] {
                let stride = size.0 as usize + pad;
                let what = format!("by {factor}, {size:?}, {pad} padding");
                for (mode, bits) in [(BinMode::Mean, 16), (BinMode::Mean, 12), (BinMode::Sum, 12)] {
                    let (cpu, on_gpu) =
                        binned::<u16>(gpu.stock(), size, bits, stride, factor, mode);
                    same(&cpu, &on_gpu, &format!("{what}, {mode:?} of {bits} bits"));
                }
                for (mode, bits) in [(BinMode::Mean, 8), (BinMode::Sum, 4)] {
                    let (cpu, on_gpu) = binned::<u8>(gpu.stock(), size, bits, stride, factor, mode);
                    same(
                        &cpu,
                        &on_gpu,
                        &format!("{what}, {mode:?} of {bits} bits of bytes"),
                    );
                }
            }
        }
    }
}

/// The superpixel on the CPU, in words, and by `stock`, of the same mosaic.
fn superpixels<S: Word + Integer>(
    stock: Stock<'_>,
    (width, height): (u32, u32),
    pattern: BayerPattern,
    bits: u8,
    stride: usize,
) -> (Vec<u16>, Vec<u16>) {
    let (sites, layout) = mosaic::<S>(width, height, pattern, bits, stride);
    let view = MosaicRef::new(layout, stride, &sites).unwrap();
    let cpu = tetera_imaging::superpixel(view);
    let cpu: Vec<u16> = (cpu.samples().iter())
        .map(|&v| Into::<u32>::into(v) as u16)
        .collect();
    let gpu = stock.gpu();
    let buffer = gpu.upload(&sites).unwrap();
    let rows = Rows::new(&buffer, width, height, 1, stride).unwrap();
    let (out, _) = stock.superpixel(rows, pattern).unwrap();
    (cpu, gpu.download(&out).unwrap())
}

#[test]
fn the_superpixel_agrees_with_its_twin_for_every_pattern() {
    let gpu = cuda_or_skip!();
    for pattern in PATTERNS {
        for size in [(2, 2), (5, 3), (64, 48), (67, 45), FULL_FRAME] {
            for pad in [0, 1] {
                let stride = size.0 as usize + pad;
                let what = format!("{pattern:?} {size:?}, {pad} padding");
                let (cpu, on_gpu) = superpixels::<u16>(gpu.stock(), size, pattern, 12, stride);
                same(&cpu, &on_gpu, &format!("{what}, words"));
                let (cpu, on_gpu) = superpixels::<u8>(gpu.stock(), size, pattern, 8, stride);
                same(&cpu, &on_gpu, &format!("{what}, bytes"));
            }
        }
    }
}

/// `axis` as the kernel takes it.
fn axis(axis: &ResizeAxis) -> Axis<'_> {
    Axis {
        input: axis.input(),
        output: axis.output(),
        taps: axis.taps(),
        start: axis.start(),
        weights: axis.weights(),
    }
}

/// A resize on the CPU and by `stock`, of the same image.
fn resized<T: Word + Integer>(
    stock: Stock<'_>,
    from: (u32, u32),
    to: (u32, u32),
    channels: u32,
    stride: usize,
) -> (Vec<T>, Vec<T>) {
    let bits = <T as Word>::BITS;
    let image = samples::<T>(from.0, from.1, channels, stride, bits);
    let view = ImageRef::new(from.0, from.1, channels as u8, stride, &image).unwrap();
    let plan = Resize::new(from.0, from.1, to.0, to.1).unwrap();
    let cpu = tetera_imaging::resize(view, &plan).unwrap();
    let gpu = stock.gpu();
    let tables = ResizeTables::upload(gpu, axis(&plan.x), axis(&plan.y)).unwrap();
    let buffer = gpu.upload(&image).unwrap();
    let rows = Rows::new(&buffer, from.0, from.1, channels, stride).unwrap();
    let out = stock.resize(rows, &tables).unwrap();
    (cpu.samples().to_vec(), gpu.download(&out).unwrap())
}

#[test]
fn resizing_agrees_with_its_twin_shrinking_enlarging_and_both() {
    let gpu = cuda_or_skip!();
    let pairs = [
        ((100, 80), (37, 23)),
        ((20, 15), (64, 50)),
        ((100, 20), (30, 60)),
        ((7, 5), (7, 5)),
        ((64, 48), (1, 1)),
        (FULL_FRAME, (960, 720)),
        ((800, 600), (1_920, 1_440)),
    ];
    for (from, to) in pairs {
        for channels in [1, 3, 4] {
            for pad in [0, 7] {
                let stride = (from.0 * channels) as usize + pad;
                let what = format!("{from:?} to {to:?}, {channels} channels, {pad} padding");
                let (cpu, on_gpu) = resized::<u16>(gpu.stock(), from, to, channels, stride);
                same(&cpu, &on_gpu, &format!("{what}, words"));
                let (cpu, on_gpu) = resized::<u8>(gpu.stock(), from, to, channels, stride);
                same(&cpu, &on_gpu, &format!("{what}, bytes"));
            }
        }
    }
}

/// The display transform on the CPU and by `stock`, of the same image.
fn displayed<T: Word + Integer>(
    stock: Stock<'_>,
    (width, height): (u32, u32),
    transform: &DisplayTransform,
    bits: u8,
    stride: usize,
) -> (Vec<u8>, Vec<u8>) {
    let channels = u32::from(transform.channels());
    let image = samples::<T>(width, height, channels, stride, bits);
    let view = ImageRef::new(width, height, channels as u8, stride, &image).unwrap();
    let cpu = tetera_imaging::display(view, transform).unwrap();
    let gpu = stock.gpu();
    let tables = DisplayTables::upload(gpu, channels, transform.tables()).unwrap();
    let buffer = gpu.upload(&image).unwrap();
    let rows = Rows::new(&buffer, width, height, channels, stride).unwrap();
    let out = stock.display(rows, &tables).unwrap();
    (cpu.samples().to_vec(), gpu.download(&out).unwrap())
}

/// Levels unlike for each of `channels`, within `bits`.
fn levels(channels: usize, bits: u8) -> Vec<Levels> {
    let full = ((1u32 << bits) - 1) as u16;
    (0..channels as u16)
        .map(|c| Levels {
            black: c * (full / 16),
            white: full - c * (full / 8),
        })
        .collect()
}

#[test]
fn the_display_transform_agrees_with_its_twin_for_every_curve_and_channel() {
    let gpu = cuda_or_skip!();
    let curves = [
        Curve::Linear,
        Curve::Srgb,
        Curve::Gamma(2.2),
        Curve::Gamma(0.45),
    ];
    for curve in curves {
        for channels in [1usize, 3, 4] {
            for (size, pad) in [((31, 17), 0), ((64, 48), 9), (FULL_FRAME, 0)] {
                let stride = size.0 as usize * channels + pad;
                let what = format!("{curve:?}, {channels} channels, {size:?}, {pad} padding");
                let words = DisplayTransform::new(&levels(channels, 12), curve).unwrap();
                let (cpu, on_gpu) = displayed::<u16>(gpu.stock(), size, &words, 12, stride);
                same(&cpu, &on_gpu, &format!("{what}, words"));
                let bytes = DisplayTransform::new(&levels(channels, 8), curve).unwrap();
                let (cpu, on_gpu) = displayed::<u8>(gpu.stock(), size, &bytes, 8, stride);
                same(&cpu, &on_gpu, &format!("{what}, bytes"));
            }
        }
    }
}

#[test]
fn each_kernel_broken_on_purpose_is_caught_by_its_twin() {
    let gpu = cuda_or_skip!();
    let caught = |what: &str, result: Result<(), String>| {
        let e = result.expect_err(&format!("the broken {what} is caught"));
        assert!(e.contains("beyond"), "{what}: {e}");
    };
    let broken = Stock::broken(&gpu);
    let size = (64, 48);
    for method in Demosaic::ALL {
        // A repeated edge reads a site of another colour: the edges differ.
        let (cpu, on_gpu) = demosaiced::<u16>(broken, size, BayerPattern::Rggb, 12, 64, method);
        caught(&format!("{method:?} demosaicing"), agree(&cpu, &on_gpu));
    }
    // A mean rounded down is off by one where a block's remainder is half or more.
    let (cpu, on_gpu) = binned::<u16>(broken, size, 12, 64, 2, BinMode::Mean);
    caught("binning", agree(&cpu, &on_gpu));
    // Greens whose sum is odd lose their half.
    let (cpu, on_gpu) = superpixels::<u16>(broken, size, BayerPattern::Bggr, 12, 64);
    caught("superpixel", agree(&cpu, &on_gpu));
    // A sum cut is off by one where it rounds up.
    let (cpu, on_gpu) = resized::<u16>(broken, (100, 80), (37, 23), 3, 300);
    caught("resize", agree(&cpu, &on_gpu));
    // Channels of unlike levels, all looked up in the first's table.
    let transform = DisplayTransform::new(&levels(3, 12), Curve::Srgb).unwrap();
    let (cpu, on_gpu) = displayed::<u16>(broken, size, &transform, 12, 64 * 3);
    caught("display transform", agree(&cpu, &on_gpu));
}

#[test]
fn a_kernel_refuses_what_it_cant_take() {
    let gpu: CudaBackend = cuda_or_skip!();
    let stock = gpu.stock();
    let sites = gpu.upload(&[0u16; 12]).unwrap();
    let small = Rows::new(&sites, 2, 2, 1, 2).unwrap();
    let e = (stock.demosaic(small, BayerPattern::Rggb, 12, Method::MalvarHeCutler)).unwrap_err();
    assert!(e.to_string().contains("at least 3 × 3, not 2 × 2"), "{e}");
    let bits = stock.demosaic(small, BayerPattern::Rggb, 17, Method::Bilinear);
    assert!(bits.is_err(), "17 bits of 16");
    let rgb = Rows::new(&sites, 2, 2, 3, 6).unwrap();
    assert!(stock.bin(rgb, 1, true).is_err(), "a mosaic is one channel");
    let tables = DisplayTables::upload(&gpu, 1, &vec![0; DisplayTables::SIZE]).unwrap();
    assert!(
        stock.display(rgb, &tables).is_err(),
        "a table for 1 channel, not 3"
    );
    assert!(
        DisplayTables::upload(&gpu, 2, &[0; 10]).is_err(),
        "short tables"
    );
    let plan = Resize::new(4, 4, 2, 2).unwrap();
    let tables = ResizeTables::upload(&gpu, axis(&plan.x), axis(&plan.y)).unwrap();
    assert!(
        stock.resize(small, &tables).is_err(),
        "a resize from 4 × 4 of 2 × 2"
    );
}
