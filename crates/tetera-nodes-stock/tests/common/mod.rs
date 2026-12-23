//! What the stock nodes' tests share: the engine, frames that look like noise, a GPU in host
//! memory that isn't CUDA, and a JPEG's size.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use tetera_compute::Compute;
use tetera_ext_api::core::frame::BayerPattern;
use tetera_ext_api::core::{Error, ManualClock, Result};
use tetera_ext_api::{Registrar, extension};
use tetera_node_api::{
    Channels, DeviceBuffer, DeviceValue, Gpu, Image, Mosaic, Sample, Value, Version,
};
use tetera_pipeline::{Engine, Options};

static COMPUTE: LazyLock<Arc<Compute>> =
    LazyLock::new(|| Arc::new(Compute::cpu_only().expect("the CPU")));

/// The stock nodes, installed as the server installs them.
pub fn registrar() -> Registrar {
    let mut registrar = Registrar::new();
    let about = extension::About::new("tetera.nodes-stock", "Stock nodes", Version::new(0, 1, 0));
    (registrar.install(&extension::from_fn(about, tetera_nodes_stock::register))).unwrap();
    registrar
}

/// An engine of the stock nodes, on the CPU and `gpu`.
pub fn engine(gpu: Option<Arc<dyn Gpu>>) -> Engine {
    Engine::new(registrar().nodes().clone(), COMPUTE.clone()).with_gpu(gpu)
}

/// Options for live runs, timed by a clock that stands still.
pub fn live() -> Options {
    Options::live(Arc::new(ManualClock::default()))
}

/// Inputs, by name.
pub fn inputs<const N: usize>(named: [(&str, Value); N]) -> BTreeMap<String, Value> {
    named.into_iter().map(|(n, v)| (n.to_owned(), v)).collect()
}

/// A sequence of numbers that looks random, and is the same every run.
pub struct Noise(u64);

impl Noise {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

/// `n` samples of `bits` bits that look like noise.
pub fn noise<T: Sample>(n: usize, bits: u8, seed: u64, from: impl Fn(u32) -> T) -> Vec<T> {
    let mut noise = Noise::new(seed);
    let full = (1u32 << bits) - 1;
    (0..n).map(|_| from(noise.next() & full)).collect()
}

/// An image of words of `bits` bits, `width × height` of `channels`, looking like noise.
pub fn words(width: u32, height: u32, channels: Channels, bits: u8) -> Image<u16> {
    let n = (width * height) as usize * channels.count();
    let samples = noise(n, bits, u64::from(width * height), |v| v as u16);
    Image::new(width, height, channels, samples).unwrap()
}

/// An image of bytes, `width × height` of `channels`, looking like noise.
pub fn bytes(width: u32, height: u32, channels: Channels) -> Image<u8> {
    let n = (width * height) as usize * channels.count();
    let samples = noise(n, 8, u64::from(width + height), |v| v as u8);
    Image::new(width, height, channels, samples).unwrap()
}

/// A mosaic of `bits` bits in words, `width × height`, of `pattern`, looking like noise.
pub fn mosaic(width: u32, height: u32, pattern: BayerPattern, bits: u8) -> Mosaic {
    Mosaic::new(pattern, bits, words(width, height, Channels::One, bits)).unwrap()
}

/// A mosaic of bytes, `width × height`, of `pattern`, looking like noise.
pub fn mosaic8(width: u32, height: u32, pattern: BayerPattern) -> Mosaic {
    Mosaic::new(pattern, 8, bytes(width, height, Channels::One)).unwrap()
}

/// A GPU's buffer in host memory: the value it holds.
#[derive(Debug)]
pub struct Held(pub Value);

impl DeviceBuffer for Held {
    fn device(&self) -> &str {
        "host:0"
    }

    fn bytes(&self) -> usize {
        let raster = self.0.raster().expect("a raster");
        raster.row_bytes() * raster.height as usize
    }
}

/// A GPU in host memory, which isn't CUDA: it counts its copies.
#[derive(Debug, Default)]
pub struct HostGpu {
    uploads: AtomicU32,
    downloads: AtomicU32,
}

impl HostGpu {
    /// Its uploads and downloads so far.
    pub fn copies(&self) -> (u32, u32) {
        let load = |n: &AtomicU32| n.load(Ordering::SeqCst);
        (load(&self.uploads), load(&self.downloads))
    }
}

impl Gpu for HostGpu {
    fn name(&self) -> &str {
        "host:0"
    }

    fn upload(&self, value: &Value) -> Result<DeviceValue> {
        let raster = (value.raster())
            .filter(|_| !value.on_gpu())
            .ok_or_else(|| Error::invalid_argument("only a raster on the host goes up"))?;
        self.uploads.fetch_add(1, Ordering::SeqCst);
        DeviceValue::new(raster, raster.row_bytes(), Arc::new(Held(value.clone())))
    }

    fn download(&self, value: &DeviceValue) -> Result<Value> {
        let held = (value.buffer_as::<Held>()).ok_or_else(|| Error::internal("not host:0's"))?;
        self.downloads.fetch_add(1, Ordering::SeqCst);
        Ok(held.0.clone())
    }
}

/// A JPEG's width and height, from its frame header; and that it starts and ends as a JPEG
/// does.
pub fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    assert_eq!(&jpeg[..2], [0xFF, 0xD8], "a JPEG starts with SOI");
    assert_eq!(&jpeg[jpeg.len() - 2..], [0xFF, 0xD9], "and ends with EOI");
    let mut at = 2;
    while at + 9 < jpeg.len() {
        assert_eq!(jpeg[at], 0xFF, "a marker at {at}");
        let marker = jpeg[at + 1];
        let length = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        if marker == 0xC0 {
            let height = u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]);
            let width = u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]);
            return (width.into(), height.into());
        }
        at += 2 + length;
    }
    panic!("no baseline frame header");
}

/// The JPEG among a run's outputs.
pub fn jpeg_of(outputs: &BTreeMap<String, Value>) -> &[u8] {
    match outputs.get("jpeg") {
        Some(Value::Encoded(jpeg)) => jpeg.bytes(),
        other => panic!("a JPEG, not {other:?}"),
    }
}
