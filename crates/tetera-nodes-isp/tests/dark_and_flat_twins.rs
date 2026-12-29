//! The corrections' kernels, `tetera-compute`'s, against their twins in `tetera-imaging`'s
//! `correct`, bit for bit, on a CUDA device (`TETERA_CUDA=1`): bytes and words, grey and
//! RGB, packed and padded rows, odd sizes and the simulated camera's full frame; each built
//! broken on purpose, its fault caught by the same comparison; and the ISP's four nodes on
//! the device against their own steps on the host. Without the variable, each test says it
//! is skipped and passes.

use serde_json::json;
use std::sync::Arc;
use tetera_compute::kernels::correct::Correct;
use tetera_compute::kernels::stock::Word;
use tetera_compute::twin::{Tolerance, Twin, compare};
use tetera_compute::{CudaBackend, cuda_or_skip};
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::node::node::run_once;
use tetera_ext_api::node::{
    AnyImage, Channels, Context, DeviceValue, Gpu, Image, Mosaic, Raster, RasterKind, SampleType,
    Sites, Value,
};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::{Device, Devices};
use tetera_ext_api::{About, Registrar, extension};
use tetera_imaging::{ImageMut, ImageRef, Integer, correct};
use tetera_nodes_isp::{Isp, Now, dark, flat};
use tetera_store::calibration::{MasterDark, MasterFlat, Measurement};

/// The simulated camera's full frame, by default: 1,600 × 1,200 sites.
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

/// `samples`, rows of `width × channels` of them `stride` apart, on `gpu`, as a value.
fn on_gpu<T: Word + Integer>(
    gpu: &CudaBackend,
    samples: &[T],
    (width, height): (u32, u32),
    channels: Channels,
    stride: usize,
) -> DeviceValue {
    let sample = match size_of::<T>() {
        1 => SampleType::U8,
        _ => SampleType::U16,
    };
    let raster = Raster {
        kind: RasterKind::Image { channels, sample },
        width,
        height,
    };
    let buffer = gpu.upload(samples).unwrap();
    buffer.into_value(raster, stride * size_of::<T>()).unwrap()
}

/// A dark subtracted on the host and by `kernels`, of frames of `size` of `channels`, their
/// rows `pad` samples longer than they need.
fn subtracted<T: Word + Integer + Twin>(
    kernels: Correct<'_>,
    size: (u32, u32),
    channels: Channels,
    pad: usize,
    full: u32,
) -> (Vec<T>, Vec<T>) {
    let (w, h) = size;
    let row = w as usize * channels.count();
    let stride = row + pad;
    let frame = samples::<T>(row, h, stride, full, 1);
    let dark = samples::<T>(row, h, stride, full, 2);
    let n = channels.count() as u8;
    let mut cpu = vec![T::default(); row * h as usize];
    correct::subtract_into(
        ImageRef::new(w, h, n, stride, &frame).unwrap(),
        ImageRef::new(w, h, n, stride, &dark).unwrap(),
        ImageMut::packed(w, h, n, &mut cpu).unwrap(),
    )
    .unwrap();
    let gpu = kernels.gpu();
    let (f, d) = (
        on_gpu(gpu, &frame, size, channels, stride),
        on_gpu(gpu, &dark, size, channels, stride),
    );
    let out = kernels.subtract::<T>(&f, &d).unwrap();
    (cpu, gpu.download(&out).unwrap())
}

/// A flat's gains applied on the host and by `kernels`, to frames of `size` of `channels`,
/// their rows `pad` samples longer than they need, clamped to `max`.
fn flattened<T: Word + Integer + Twin>(
    kernels: Correct<'_>,
    size: (u32, u32),
    channels: Channels,
    pad: usize,
    full: u32,
    max: u32,
) -> (Vec<T>, Vec<T>) {
    let (w, h) = size;
    let row = w as usize * channels.count();
    let stride = row + pad;
    let frame = samples::<T>(row, h, stride, full, 3);
    // Gains from none to sixteen times, most of them near one.
    let mut noise = Noise::new(4);
    let gains: Vec<u16> = (0..row * h as usize)
        .map(|_| match noise.next() % 16 {
            0 => 0,
            1 => u16::MAX,
            n => (3_500 + n * 97 + noise.next() % 1_000) as u16,
        })
        .collect();
    let n = channels.count() as u8;
    let mut cpu = vec![T::default(); row * h as usize];
    correct::flatten_into(
        ImageRef::new(w, h, n, stride, &frame).unwrap(),
        ImageRef::new(w, h, n, row, &gains).unwrap(),
        max,
        ImageMut::packed(w, h, n, &mut cpu).unwrap(),
    )
    .unwrap();
    let gpu = kernels.gpu();
    let (f, g) = (
        on_gpu(gpu, &frame, size, channels, stride),
        on_gpu(gpu, &gains, size, channels, row),
    );
    let out = kernels.flatten::<T>(&f, &g, max).unwrap();
    (cpu, gpu.download(&out).unwrap())
}

const SIZES: [(u32, u32); 5] = [(1, 1), (5, 4), (33, 18), (67, 45), FULL_FRAME];

#[test]
fn subtracting_a_dark_agrees_with_its_twin_for_every_size_channels_and_sample() {
    let gpu = cuda_or_skip!();
    for size in SIZES {
        for channels in [Channels::One, Channels::Three] {
            for pad in [0, 7] {
                let what = format!("{size:?} of {channels:?}, {pad} padding");
                let (cpu, on) = subtracted::<u16>(gpu.correct(), size, channels, pad, 4_095);
                same(&cpu, &on, &format!("{what}, 12 bits"));
                let (cpu, on) = subtracted::<u16>(gpu.correct(), size, channels, pad, 65_535);
                same(&cpu, &on, &format!("{what}, 16 bits"));
                let (cpu, on) = subtracted::<u8>(gpu.correct(), size, channels, pad, 255);
                same(&cpu, &on, &format!("{what}, bytes"));
            }
        }
    }
}

#[test]
fn a_flat_fields_gains_agree_with_their_twin_for_every_size_channels_sample_and_full_scale() {
    let gpu = cuda_or_skip!();
    for size in SIZES {
        for channels in [Channels::One, Channels::Three] {
            for pad in [0, 7] {
                let what = format!("{size:?} of {channels:?}, {pad} padding");
                for max in [1_023, 4_095, 65_535, 1 << 20] {
                    let (cpu, on) =
                        flattened::<u16>(gpu.correct(), size, channels, pad, 4_095, max);
                    same(&cpu, &on, &format!("{what}, words to {max}"));
                }
                for max in [100, 255, 1 << 12] {
                    let (cpu, on) = flattened::<u8>(gpu.correct(), size, channels, pad, 255, max);
                    same(&cpu, &on, &format!("{what}, bytes to {max}"));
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
    let broken = Correct::broken(&gpu);
    let size = (64, 48);
    // A dark above its frame wraps around, where it should stop at zero.
    let (cpu, on) = subtracted::<u16>(broken, size, Channels::One, 0, 4_095);
    caught("dark subtraction", agree(&cpu, &on));
    let (cpu, on) = subtracted::<u8>(broken, size, Channels::Three, 5, 255);
    caught("dark subtraction of bytes", agree(&cpu, &on));
    // A product cut, where it should round, is one short half the time.
    let (cpu, on) = flattened::<u16>(broken, size, Channels::One, 0, 4_095, 4_095);
    caught("flat field", agree(&cpu, &on));
}

#[test]
fn a_kernel_refuses_frames_and_masters_of_unlike_shapes() {
    let gpu = cuda_or_skip!();
    let kernels = gpu.correct();
    let frame = on_gpu(&gpu, &[0u16; 12], (2, 2), Channels::Three, 6);
    let grey = on_gpu(&gpu, &[0u16; 12], (4, 3), Channels::One, 4);
    assert!(
        kernels.subtract::<u16>(&frame, &grey).is_err(),
        "unlike shapes"
    );
    assert!(
        kernels.flatten::<u16>(&frame, &grey, 4_095).is_err(),
        "unlike shapes"
    );
    let bytes = on_gpu(&gpu, &[0u8; 12], (2, 2), Channels::Three, 6);
    assert!(
        kernels.subtract::<u16>(&bytes, &bytes).is_err(),
        "bytes as words"
    );
}

/// The ISP, its nodes installed, attached to a fake camera in `mode` and `format`, with a
/// set for it of a dark, an offset that varies a little from site to site, and a flat,
/// darker towards its edges; and a frame of the camera, lit as the flat is.
fn isp_with_a_set(format: PixelFormat, mode: u32) -> (Arc<Isp>, Registrar, Value) {
    let clock = ManualClock::default();
    let camera = Arc::new(FakeCamera::new(Arc::new(clock.clone()), 30.0));
    let mut config = camera.config();
    (config.mode, config.format) = (mode, format);
    camera.configure(&config).unwrap();
    let config = camera.config();
    let now = Now::of(&camera.capabilities(), &config, None).unwrap();
    let (w, h) = (now.setup.width, now.setup.height);
    let folder = std::env::temp_dir().join(format!(
        "tetera-nodes-isp-twins-{}-{mode}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    let settings = Arc::new(MemorySettings::new());
    let clock: Arc<dyn Clock> = Arc::new(clock);
    let sets = tetera_store::calibration::open(&folder, settings, clock).unwrap();
    let isp = Arc::new(Isp::new(sets.clone()));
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
    let mosaic = matches!(format, PixelFormat::Bayer16 { .. });
    let (full, frame_full) = match mosaic {
        true => (4_095u32, 4_095u32),
        false => (255, 255),
    };
    let field = |x: u32, y: u32| {
        let (dx, dy) = (
            f64::from(x) / f64::from(w) - 0.5,
            f64::from(y) / f64::from(h) - 0.5,
        );
        1.0 - 0.6 * (dx * dx + dy * dy)
    };
    let made = |f: &dyn Fn(u32, u32) -> u32| -> Value {
        let values: Vec<u32> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect();
        match mosaic {
            true => {
                let words = values.iter().map(|v| *v as u16).collect();
                let sites = Image::new(w, h, Channels::One, words).unwrap();
                let PixelFormat::Bayer16 { pattern, .. } = format else {
                    unreachable!()
                };
                Value::Raw(Mosaic::new(pattern, 12, Sites::from(sites)).unwrap())
            }
            false => {
                let bytes = values.iter().map(|v| *v as u8).collect();
                Image::new(w, h, Channels::One, bytes).unwrap().into()
            }
        }
    };
    let offset = full / 40;
    let dark = made(&|x, y| offset + (x * 7 + y * 3) % 5);
    let flat = made(&|x, y| offset + (f64::from(full / 2) * field(x, y)) as u32);
    let darks = vec![(
        MasterDark {
            exposure_ms: now.exposure_ms,
            gain: now.gain,
            pixels: dark,
        },
        json!({}),
    )];
    sets.record(&now.setup, Measurement::Darks(darks), 10)
        .unwrap();
    let flat = MasterFlat {
        exposure_ms: now.exposure_ms,
        gain: now.gain,
        pixels: flat,
    };
    sets.record(&now.setup, Measurement::Flat(flat, json!({})), 10)
        .unwrap();
    let frame = made(&|x, y| {
        let lit = f64::from(frame_full / 3) * field(x, y);
        offset + lit as u32 + (x ^ y) % 3
    });
    (isp, registrar, frame)
}

/// `frame` through the node `node` on the host and on `gpu`: what each gave, on the host.
fn both(
    gpu: &CudaBackend,
    registrar: &Registrar,
    id: &str,
    frame: &Value,
) -> (Vec<Value>, Vec<Value>) {
    let nodes = registrar.nodes();
    let node = nodes.find(id, None).unwrap();
    let cpu = run_once(&**node, &json!({}), &Context::cpu(), &[frame]).unwrap();
    let up = Value::Device(Gpu::upload(gpu, frame).unwrap());
    let on = run_once(&**node, &json!({}), &Context::on_gpu(gpu), &[&up]).unwrap();
    let down = on.iter().map(|v| match v {
        Value::Device(v) => Gpu::download(gpu, v).unwrap(),
        other => panic!("{id} gave {} on the host", other.port_type()),
    });
    (cpu, down.collect())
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

#[test]
fn the_isps_nodes_on_the_gpu_agree_with_their_steps_on_the_host() {
    let gpu = cuda_or_skip!();
    let bayer = PixelFormat::Bayer16 {
        pattern: tetera_ext_api::core::frame::BayerPattern::Rggb,
        significant_bits: 12,
    };
    for (format, mode, image) in [(bayer, 0, false), (PixelFormat::Mono8, 1, true)] {
        let (_isp, registrar, frame) = isp_with_a_set(format, mode);
        let (dark_node, flat_node) = match image {
            true => (dark::IMAGE_NODE, flat::IMAGE_NODE),
            false => (dark::NODE, flat::NODE),
        };
        let (cpu, on) = both(&gpu, &registrar, dark_node, &frame);
        assert_eq!(cpu.len(), on.len());
        assert_ne!(
            numbers(&cpu[0]),
            numbers(&frame),
            "{dark_node} corrected it"
        );
        for (c, g) in cpu.iter().zip(&on) {
            same(&numbers(c), &numbers(g), dark_node);
        }
        let less = &cpu[0];
        let (cpu, on) = both(&gpu, &registrar, flat_node, less);
        assert_ne!(numbers(&cpu[0]), numbers(less), "{flat_node} corrected it");
        for (c, g) in cpu.iter().zip(&on) {
            same(&numbers(c), &numbers(g), flat_node);
        }
    }
}
