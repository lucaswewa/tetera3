//! The colour's and the denoising's kernels, `tetera-compute`'s, against their twins in
//! `tetera-imaging`'s `colour` and `denoise`, bit for bit, on a CUDA device (`TETERA_CUDA=1`):
//! bytes and words, every Bayer pattern and RGB, grey for the denoising, packed and padded
//! rows, odd sizes; each built broken on purpose, its fault caught by the same comparison; and
//! the ISP's colour and denoising nodes on the device against their own steps on the host.
//! Without the variable, each test says it is skipped and passes.

use serde_json::json;
use std::sync::Arc;
use tetera_compute::kernels::isp::{DeviceTemporal, IspKernels};
use tetera_compute::kernels::stock::Word;
use tetera_compute::twin::{Tolerance, Twin, compare};
use tetera_compute::{CudaBackend, cuda_or_skip};
use tetera_ext_api::core::frame::BayerPattern;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::node::{
    AnyImage, Channels, Context, DeviceValue, Gpu, Image, Mosaic, Raster, RasterKind, SampleType,
    Sites, Value,
};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::{Device, Devices};
use tetera_ext_api::{About, Registrar, extension};
use tetera_imaging::colour::{self, Colours};
use tetera_imaging::denoise::{self, Bilateral, TemporalMean};
use tetera_imaging::{ImageMut, ImageRef, Integer};
use tetera_nodes_isp::Isp;
use tetera_nodes_isp::colour::{BALANCE_IMAGE_NODE, BALANCE_NODE, MATRIX_NODE};
use tetera_nodes_isp::denoise::{BILATERAL_NODE, TEMPORAL_NODE};
use tetera_store::calibration::{ColourMatrix, Measurement};

/// Sizes from a pixel to a preview's, odd ones among them.
const SIZES: [(u32, u32); 5] = [(1, 1), (5, 4), (33, 18), (67, 45), (320, 240)];

/// The simulated camera's full frame, by default: 1,600 × 1,200 sites.
const FULL_FRAME: (u32, u32) = (1_600, 1_200);

/// Gains in 1/4096ths: a white balance's, and its extremes.
const GAINS: [[u16; 3]; 2] = [[8_192, 4_096, 6_144], [0, u16::MAX, 4_097]];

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

/// `height` rows of `row` samples up to `full`, `stride` apart, the padding at the largest
/// value a sample holds, so that a kernel that read it would show. One sample in eight is 0
/// and one in eight `full`, to reach the clamps.
fn samples<T: Integer>(row: usize, height: u32, stride: usize, full: u32, seed: u64) -> Vec<T> {
    let mut noise = Noise::new(seed ^ (row as u64) << 20 ^ u64::from(height) << 4);
    let mut out = vec![T::MAX; stride * (height as usize - 1) + row];
    for y in 0..height as usize {
        for v in &mut out[y * stride..y * stride + row] {
            let n = noise.next();
            *v = T::saturating_from(match n % 8 {
                0 => 0,
                1 => full,
                _ => (n >> 3) % (full + 1),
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

/// The sample type of `T`.
fn sample_of<T>() -> SampleType {
    match size_of::<T>() {
        1 => SampleType::U8,
        _ => SampleType::U16,
    }
}

/// `samples`, rows of `width × channels` of them `stride` apart, on `gpu`, as an image, or as
/// a mosaic of `pattern`.
fn on_gpu<T: Word + Integer>(
    gpu: &CudaBackend,
    samples: &[T],
    (width, height): (u32, u32),
    kind: Kind,
    stride: usize,
) -> DeviceValue {
    let sample = sample_of::<T>();
    let kind = match kind {
        Kind::Image(channels) => RasterKind::Image { channels, sample },
        Kind::Mosaic(pattern) => RasterKind::Raw {
            pattern,
            significant_bits: <T as Word>::BITS,
            sample,
        },
    };
    let raster = Raster {
        kind,
        width,
        height,
    };
    let buffer = gpu.upload(samples).unwrap();
    buffer.into_value(raster, stride * size_of::<T>()).unwrap()
}

/// What a frame is.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Image(Channels),
    Mosaic(BayerPattern),
}

impl Kind {
    fn channels(self) -> usize {
        match self {
            Kind::Image(c) => c.count(),
            Kind::Mosaic(_) => 1,
        }
    }
}

/// A frame of `size` and `kind`, its rows `pad` samples longer than they need: on the host,
/// and on `gpu`.
struct Frame<T> {
    size: (u32, u32),
    channels: u8,
    stride: usize,
    host: Vec<T>,
    device: DeviceValue,
}

impl<T: Word + Integer> Frame<T> {
    fn new(
        gpu: &CudaBackend,
        size: (u32, u32),
        kind: Kind,
        pad: usize,
        full: u32,
        seed: u64,
    ) -> Self {
        let row = size.0 as usize * kind.channels();
        let stride = row + pad;
        let host = samples::<T>(row, size.1, stride, full, seed);
        let device = on_gpu(gpu, &host, size, kind, stride);
        Self {
            size,
            channels: kind.channels() as u8,
            stride,
            host,
            device,
        }
    }

    fn view(&self) -> ImageRef<'_, T> {
        ImageRef::new(
            self.size.0,
            self.size.1,
            self.channels,
            self.stride,
            &self.host,
        )
        .unwrap()
    }

    fn packed(&self) -> Vec<T> {
        vec![T::default(); self.size.0 as usize * self.size.1 as usize * self.channels as usize]
    }
}

/// A white balance on the host and by `kernels`, of a frame of `size` and `kind`.
fn balanced<T: Word + Integer + Twin>(
    kernels: IspKernels<'_>,
    size: (u32, u32),
    kind: Kind,
    pad: usize,
    (full, max): (u32, u32),
    gains: [u16; 3],
) -> (Vec<T>, Vec<T>) {
    let gpu = kernels.gpu();
    let frame = Frame::<T>::new(gpu, size, kind, pad, full, 1);
    let colours = match kind {
        Kind::Mosaic(pattern) => Colours::Mosaic(pattern),
        Kind::Image(_) => Colours::Rgb,
    };
    let mut cpu = frame.packed();
    let out = ImageMut::packed(size.0, size.1, frame.channels, &mut cpu).unwrap();
    colour::balance_into(frame.view(), colours, gains, max, out).unwrap();
    let gains = on_gpu(gpu, &gains, (3, 1), Kind::Image(Channels::One), 3);
    let on = kernels.balance::<T>(&frame.device, &gains, max).unwrap();
    (cpu, gpu.download(&on).unwrap())
}

/// A colour matrix on the host and by `kernels`, of an RGB frame of `size`.
fn matrixed<T: Word + Integer + Twin>(
    kernels: IspKernels<'_>,
    size: (u32, u32),
    pad: usize,
    (full, max): (u32, u32),
    matrix: [i32; 9],
) -> (Vec<T>, Vec<T>) {
    let gpu = kernels.gpu();
    let frame = Frame::<T>::new(gpu, size, Kind::Image(Channels::Three), pad, full, 2);
    let mut cpu = frame.packed();
    let out = ImageMut::packed(size.0, size.1, 3, &mut cpu).unwrap();
    colour::colour_matrix_into(frame.view(), &matrix, max, out).unwrap();
    let floats: Vec<f32> = matrix.iter().map(|m| *m as f32).collect();
    let floats: Value = Image::new(9, 1, Channels::One, floats).unwrap().into();
    let on_device = Gpu::upload(gpu, &floats).unwrap();
    let on = kernels
        .colour_matrix::<T>(&frame.device, &on_device, max)
        .unwrap();
    (cpu, gpu.download(&on).unwrap())
}

/// Six frames through a temporal mean of `window` on the host and by `kernels`: each mean.
fn averaged<T: Word + Integer + Twin>(
    kernels: IspKernels<'_>,
    size: (u32, u32),
    channels: Channels,
    pad: usize,
    window: u32,
) -> Vec<(Vec<T>, Vec<T>)> {
    let gpu = kernels.gpu();
    let full = (1u32 << <T as Word>::BITS) - 1;
    let mut host = TemporalMean::<T>::new(window).unwrap();
    let shape = (size.0, size.1, channels.count() as u32);
    let mut device = DeviceTemporal::<T>::new(gpu, window, shape).unwrap();
    (0..6)
        .map(|k| {
            let frame = Frame::<T>::new(gpu, size, Kind::Image(channels), pad, full, 10 + k);
            let cpu = host.push(frame.view()).unwrap().into_samples();
            let on = device.push(kernels, &frame.device).unwrap();
            (cpu, gpu.download(&on).unwrap())
        })
        .collect()
}

/// A bilateral filter of `sigmas` on the host and by `kernels`, of a frame of `size`.
fn filtered<T: Word + Integer + Twin>(
    kernels: IspKernels<'_>,
    size: (u32, u32),
    channels: Channels,
    pad: usize,
    (sigma_spatial, sigma_range): (f64, f64),
) -> (Vec<T>, Vec<T>) {
    let gpu = kernels.gpu();
    let full = (1u32 << <T as Word>::BITS) - 1;
    let frame = Frame::<T>::new(gpu, size, Kind::Image(channels), pad, full, 3);
    let filter = Bilateral::new(sigma_spatial, sigma_range * f64::from(full)).unwrap();
    let mut cpu = frame.packed();
    let out = ImageMut::packed(size.0, size.1, frame.channels, &mut cpu).unwrap();
    denoise::bilateral_into(frame.view(), &filter, out).unwrap();
    let tables = kernels.upload_bilateral(filter.radius(), filter.spatial(), filter.range());
    let on = kernels
        .bilateral::<T>(&frame.device, &tables.unwrap())
        .unwrap();
    (cpu, gpu.download(&on).unwrap())
}

const PATTERNS: [BayerPattern; 4] = [
    BayerPattern::Rggb,
    BayerPattern::Grbg,
    BayerPattern::Gbrg,
    BayerPattern::Bggr,
];

#[test]
fn a_white_balance_agrees_with_its_twin_on_every_pattern_and_on_rgb() {
    let gpu = cuda_or_skip!();
    let mut kinds: Vec<Kind> = PATTERNS.into_iter().map(Kind::Mosaic).collect();
    kinds.push(Kind::Image(Channels::Three));
    for size in SIZES.into_iter().chain([FULL_FRAME]) {
        for kind in &kinds {
            for pad in [0, 7] {
                for gains in GAINS {
                    let what = format!("{size:?} of {kind:?}, {pad} padding, {gains:?}");
                    let (cpu, on) =
                        balanced::<u16>(gpu.isp(), size, *kind, pad, (4_095, 4_095), gains);
                    same(&cpu, &on, &format!("{what}, 12 bits"));
                    let (cpu, on) =
                        balanced::<u16>(gpu.isp(), size, *kind, pad, (65_535, 65_535), gains);
                    same(&cpu, &on, &format!("{what}, 16 bits"));
                    let (cpu, on) = balanced::<u8>(gpu.isp(), size, *kind, pad, (255, 255), gains);
                    same(&cpu, &on, &format!("{what}, bytes"));
                }
            }
        }
    }
}

#[test]
fn a_colour_matrix_agrees_with_its_twin_for_every_size_sample_and_full_scale() {
    let gpu = cuda_or_skip!();
    let push = colour::fixed_matrix(&[
        [1.5, -0.25, -0.25],
        [-0.25, 1.5, -0.25],
        [-0.25, -0.25, 1.5],
    ]);
    let wild = [1 << 20, -(1 << 20), 3, -7, 16_384, 0, 999_999, -999_999, 1];
    for matrix in [push.unwrap(), wild] {
        for size in SIZES.into_iter().chain([FULL_FRAME]) {
            for pad in [0, 5] {
                let what = format!("{size:?}, {pad} padding, {matrix:?}");
                for max in [1_023, 4_095, 65_535] {
                    let (cpu, on) = matrixed::<u16>(gpu.isp(), size, pad, (4_095, max), matrix);
                    same(&cpu, &on, &format!("{what}, words to {max}"));
                }
                let (cpu, on) = matrixed::<u8>(gpu.isp(), size, pad, (255, 255), matrix);
                same(&cpu, &on, &format!("{what}, bytes"));
            }
        }
    }
}

#[test]
fn a_temporal_mean_agrees_with_its_twin_frame_by_frame_over_its_window() {
    let gpu = cuda_or_skip!();
    for size in SIZES {
        for channels in [Channels::One, Channels::Three] {
            for pad in [0, 3] {
                for window in [1, 3, 4, 64] {
                    let what = format!("{size:?} of {channels:?}, {pad} padding, {window} frames");
                    for (k, (cpu, on)) in averaged::<u16>(gpu.isp(), size, channels, pad, window)
                        .iter()
                        .enumerate()
                    {
                        same(cpu, on, &format!("{what}, words, frame {k}"));
                    }
                    for (k, (cpu, on)) in averaged::<u8>(gpu.isp(), size, channels, pad, window)
                        .iter()
                        .enumerate()
                    {
                        same(cpu, on, &format!("{what}, bytes, frame {k}"));
                    }
                }
            }
        }
    }
}

#[test]
fn a_bilateral_filter_agrees_with_its_twin_for_every_size_channels_and_sigma() {
    let gpu = cuda_or_skip!();
    for size in SIZES.into_iter().skip(1) {
        for channels in [Channels::One, Channels::Three] {
            for pad in [0, 3] {
                for sigmas in [(1.0, 0.02), (0.4, 0.5), (1.5, 0.002)] {
                    let what = format!("{size:?} of {channels:?}, {pad} padding, {sigmas:?}");
                    let (cpu, on) = filtered::<u16>(gpu.isp(), size, channels, pad, sigmas);
                    same(&cpu, &on, &format!("{what}, words"));
                    let (cpu, on) = filtered::<u8>(gpu.isp(), size, channels, pad, sigmas);
                    same(&cpu, &on, &format!("{what}, bytes"));
                }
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
    let broken = IspKernels::broken(&gpu);
    let size = (64, 48);
    // Every row's colours taken as the first row's: the greens and blues swapped below it.
    let mosaic = Kind::Mosaic(BayerPattern::Rggb);
    let (cpu, on) = balanced::<u16>(broken, size, mosaic, 0, (4_095, 4_095), GAINS[0]);
    caught("white balance", agree(&cpu, &on));
    // A sum cut, where it should round.
    let push = colour::fixed_matrix(&[[1.3, -0.2, -0.1], [-0.15, 1.4, -0.25], [-0.05, -0.3, 1.35]]);
    let (cpu, on) = matrixed::<u16>(broken, size, 0, (4_095, 4_095), push.unwrap());
    caught("colour matrix", agree(&cpu, &on));
    // A mean cut, where it should round.
    let means = averaged::<u16>(broken, size, Channels::One, 0, 3);
    caught("temporal mean", agree(&means[2].0, &means[2].1));
    // The edges repeated, where they should be mirrored.
    let (cpu, on) = filtered::<u16>(broken, size, Channels::Three, 0, (1.5, 0.2));
    caught("bilateral filter", agree(&cpu, &on));
}

/// The ISP, its nodes installed, attached to a fake colour camera, with a set for it of a
/// white balance and a colour matrix.
fn isp_with_colour() -> Registrar {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let camera = Arc::new(FakeCamera::new(clock.clone(), 30.0));
    let folder = std::env::temp_dir().join(format!(
        "tetera-nodes-isp-colour-twins-{}",
        std::process::id()
    ));
    let sets = tetera_store::calibration::open(&folder, Arc::new(MemorySettings::new()), clock);
    let isp = Arc::new(Isp::new(sets.unwrap()));
    let mut registrar = Registrar::new();
    let about = About::new(
        tetera_nodes_isp::EXTENSION,
        "The ISP",
        Version::new(0, 1, 0),
    );
    let register = tetera_nodes_isp::register_with(isp.clone());
    registrar
        .install(&extension::from_fn(about, register))
        .unwrap();
    isp.attach(&Devices::new().with(Device::Camera(camera)));
    let now = isp.now().unwrap();
    let gains = [1.9, 1.0, 2.3];
    let sets = isp.calibrations();
    sets.record(&now.setup, Measurement::WhiteBalance(gains, json!({})), 10)
        .unwrap();
    let matrix = ColourMatrix {
        matrix: [[1.4, -0.3, -0.1], [-0.2, 1.5, -0.3], [0.0, -0.4, 1.4]],
        white_balance: gains,
    };
    sets.record(&now.setup, Measurement::ColourMatrix(matrix, json!({})), 10)
        .unwrap();
    registrar
}

/// A value's samples, as numbers.
fn numbers(value: &Value) -> Vec<u32> {
    match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U16(s) => s.rows().flatten().map(|v| u32::from(*v)).collect(),
            Sites::U8(s) => s.rows().flatten().map(|v| u32::from(*v)).collect(),
        },
        Value::Image(AnyImage::U8(i)) => i.rows().flatten().map(|v| u32::from(*v)).collect(),
        Value::Image(AnyImage::U16(i)) => i.rows().flatten().map(|v| u32::from(*v)).collect(),
        other => panic!("{}", other.port_type()),
    }
}

/// Frames of the camera's sizes: its mosaic, and RGB images of words and of bytes.
fn frames(k: u64) -> [Value; 3] {
    let (w, h) = (640u32, 480u32);
    let n = (w * h) as usize;
    let words = samples::<u16>(n, 1, n, 4_095, k);
    let sites = Image::new(w, h, Channels::One, words).unwrap();
    let mosaic = Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites)).unwrap());
    let rgb = samples::<u16>(3 * n, 1, 3 * n, 4_095, k + 1);
    let rgb: Value = Image::new(w, h, Channels::Three, rgb).unwrap().into();
    let bytes = samples::<u8>(3 * n, 1, 3 * n, 255, k + 2);
    let bytes: Value = Image::new(w, h, Channels::Three, bytes).unwrap().into();
    [mosaic, rgb, bytes]
}

#[test]
fn the_colour_and_denoising_nodes_on_the_gpu_agree_with_their_steps_on_the_host() {
    let gpu = cuda_or_skip!();
    let registrar = isp_with_colour();
    let nodes = registrar.nodes();
    let cases = [
        (BALANCE_NODE, json!({}), 0),
        (BALANCE_IMAGE_NODE, json!({"significant_bits": 12}), 1),
        (BALANCE_IMAGE_NODE, json!({}), 2),
        (MATRIX_NODE, json!({"significant_bits": 12}), 1),
        (MATRIX_NODE, json!({}), 2),
        (TEMPORAL_NODE, json!({"window": 3}), 1),
        (TEMPORAL_NODE, json!({}), 2),
        (BILATERAL_NODE, json!({}), 1),
        (
            BILATERAL_NODE,
            json!({"sigma_spatial": 2.0, "sigma_range": 0.1}),
            2,
        ),
    ];
    for (id, params, which) in cases {
        let node = nodes.find(id, None).unwrap();
        let (mut on_host, mut on_device) = (
            node.prepare(&params).unwrap(),
            node.prepare(&params).unwrap(),
        );
        for k in 0..4 {
            let frame = &frames(k * 3)[which];
            let cpu = on_host.run(&Context::cpu(), &[frame]).unwrap();
            let up = Value::Device(Gpu::upload(&gpu, frame).unwrap());
            let on = on_device.run(&Context::on_gpu(&gpu), &[&up]).unwrap();
            assert_eq!(cpu.len(), on.len(), "{id}");
            if id != TEMPORAL_NODE || k > 0 {
                assert_ne!(
                    numbers(&cpu[0]),
                    numbers(frame),
                    "{id} {params} changed frame {k}"
                );
            }
            for (c, g) in cpu.iter().zip(&on) {
                let Value::Device(g) = g else {
                    panic!("{id} gave {} on the host", g.port_type())
                };
                let down = Gpu::download(&gpu, g).unwrap();
                same(
                    &numbers(c),
                    &numbers(&down),
                    &format!("{id} {params}, frame {k}"),
                );
            }
        }
    }
}
