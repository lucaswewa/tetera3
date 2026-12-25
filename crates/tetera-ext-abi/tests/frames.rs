//! Frames and images across ABI 1, through the fixtures' libraries as the server loads them
//! (P2.10b): every value the pipeline has on the host, through a library's step both ways; a
//! library's node inverting a camera's frame in a pipeline beside the stock nodes, its
//! output a buffer the host made; the same nodes built in giving the same; and a step that
//! keeps what it is lent, refused at each run as the server goes on.
//!
//! The libraries are built by the gates before the tests: see `libraries.rs`. This test's
//! allocator watches where its large allocations are, so that a test can tell the host's
//! buffers from a library's, which the library's own allocator makes.
//!
//! Ported from Tetera's `tetera-ext/src/tests/calls.rs`.

mod common;

use common::{about, library};
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tetera_compute::Compute;
use tetera_core::frame::{BayerPattern, FrameLayout, FramePool, HostAllocator, PixelFormat};
use tetera_core::{ErrorKind, ManualClock, Result};
use tetera_ext_abi::load;
use tetera_ext_api::{About, Provides, Registrar, extension};
use tetera_node_api::{
    AnyImage, Channels, Context, DeviceBuffer, DeviceValue, Encoded, Encoding, Image, Mask, Mosaic,
    Recipe, Sites, Step, Table, Value, Version,
};
use tetera_pipeline::{Engine, Options, Plan};

/// The system's allocator, which also keeps where each of its live allocations of
/// [`WATCHED`] bytes or more starts.
struct Watching;

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// Allocations this large are watched: frames', not the many small ones.
const WATCHED: usize = 1 << 20;

/// Where the live watched allocations start; 0 for a free slot.
static LIVE: [AtomicUsize; 256] = [const { AtomicUsize::new(0) }; 256];

/// Notes that an allocation of `size` bytes starts at `at`, if it is watched.
fn watch(at: *mut u8, size: usize) {
    if at.is_null() || size < WATCHED {
        return;
    }
    let at = at as usize;
    let free = |slot: &AtomicUsize| {
        (slot.compare_exchange(0, at, Ordering::AcqRel, Ordering::Relaxed)).is_ok()
    };
    // Full, it misses one: a test then fails, never passes, for it.
    let _ = LIVE.iter().any(free);
}

/// Notes that the allocation of `size` bytes at `at` is freed.
fn unwatch(at: *mut u8, size: usize) {
    if size < WATCHED {
        return;
    }
    let at = at as usize;
    let freed = |slot: &AtomicUsize| {
        (slot.compare_exchange(at, 0, Ordering::AcqRel, Ordering::Relaxed)).is_ok()
    };
    let _ = LIVE.iter().any(freed);
}

/// Whether a live allocation of this test's, of [`WATCHED`] bytes or more, starts at `at`.
/// A library's allocations are its own allocator's, which this one never sees.
fn the_hosts(at: *const u8) -> bool {
    let at = at as usize;
    LIVE.iter().any(|slot| slot.load(Ordering::Acquire) == at)
}

// SAFETY: each function is the system allocator's, called as it was; watching notes
// addresses alone, and allocates nothing.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as the caller ensures for this allocator.
        let at = unsafe { System.alloc(layout) };
        watch(at, layout.size());
        at
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as the caller ensures for this allocator.
        let at = unsafe { System.alloc_zeroed(layout) };
        watch(at, layout.size());
        at
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unwatch(at, layout.size());
        // SAFETY: as the caller ensures: `at` is this allocator's, of `layout`.
        unsafe { System.dealloc(at, layout) };
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as the caller ensures: `at` is this allocator's, of `layout`.
        let moved = unsafe { System.realloc(at, layout, size) };
        if !moved.is_null() {
            unwatch(at, layout.size());
            watch(moved, size);
        }
        moved
    }
}

#[test]
fn the_test_allocator_watches_its_large_allocations_while_they_live() {
    let frame = vec![0_u8; 2 << 20];
    assert!(the_hosts(frame.as_ptr()));
    let small = Box::new([0_u8; 64]);
    assert!(!the_hosts(small.as_ptr()), "a small one isn't watched");
    let at = frame.as_ptr();
    drop(frame);
    assert!(!the_hosts(at), "freed");
}

/// What a manifest provides: these nodes.
fn provides(nodes: &[&str]) -> Provides {
    Provides {
        nodes: nodes.iter().map(|&n| n.to_owned()).collect(),
        ..Provides::default()
    }
}

/// A registrar with the pipeline's stock nodes.
fn stock() -> Registrar {
    let mut registrar = Registrar::new();
    let about = About::new(
        "tetera.pipeline",
        "The pipeline's glue",
        Version::new(0, 1, 0),
    );
    (registrar.install(&extension::from_fn(about, tetera_pipeline::register))).unwrap();
    registrar
}

/// The stock nodes, and fixture `name`'s library, which provides `nodes`, loaded and checked
/// against its manifest, as the server installs it.
fn from_its_dll(name: &str, about: About, nodes: &[&str]) -> Registrar {
    let library = load(about, &library(name)).unwrap();
    library.check(&provides(nodes)).unwrap();
    let mut registrar = stock();
    registrar.install(&library).unwrap();
    registrar
}

/// The stock nodes, and the echo fixture's library.
fn echo() -> Registrar {
    let echo = ext_fixture_echo::about();
    from_its_dll("ext-fixture-echo", echo, &ext_fixture_echo::NODES)
}

/// The stock nodes, and the echo fixture built in, as the server builds in an extension.
fn echo_built_in() -> Registrar {
    let mut registrar = stock();
    let echo = extension::from_fn(ext_fixture_echo::about(), ext_fixture_echo::register);
    registrar.install(&echo).unwrap();
    registrar
}

/// A step of `registrar`'s node `id`, prepared.
fn step(registrar: &Registrar, id: &str) -> Box<dyn Step> {
    let node = registrar.nodes().get(id, &Version::new(1, 0, 0)).unwrap();
    node.item.prepare(&json!({})).unwrap()
}

/// `step` run on `inputs`.
fn run(step: &mut dyn Step, inputs: &[Value]) -> Result<Vec<Value>> {
    let inputs: Vec<&Value> = inputs.iter().collect();
    step.run(&Context::cpu(), &inputs)
}

/// `recipe`, planned to run in a batch on the CPU with `registrar`'s nodes.
fn plan(registrar: &Registrar, recipe: &serde_json::Value) -> Plan {
    let compute = Arc::new(Compute::cpu_only().expect("the CPU computes"));
    let engine = Engine::new(registrar.nodes().clone(), compute);
    let recipe = Recipe::from_json(&recipe.to_string()).expect("a recipe");
    let options = Options::batch(Arc::new(ManualClock::default()));
    engine.plan(&recipe, options).unwrap()
}

/// A frame as the simulated camera gives one by default: 1,600 × 1,200 sites of an RGGB
/// mosaic, 12 significant bits in 16-bit words, from a pool of frames as a camera fills
/// them, each site a value of its place.
fn camera_frame() -> Value {
    let format = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
    let layout = FrameLayout::new(format, 1_600, 1_200).unwrap();
    let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
    let mut frame = pool.take().unwrap();
    let rows = frame.data_mut().chunks_exact_mut(layout.stride);
    for (y, row) in rows.enumerate() {
        for (x, site) in row[..layout.row_bytes()]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            *site = (((x * 7 + y * 13) % 4_096) as u16).to_le_bytes();
        }
    }
    Value::from_frame(&frame.freeze()).unwrap()
}

/// A mosaic of `bits`-bit sites of `pattern`, 4 × 2.
fn mosaic<T>(pattern: BayerPattern, bits: u8, sites: [T; 8]) -> Value
where
    T: tetera_node_api::Sample + Copy,
    Image<T>: Into<Sites>,
{
    let sites = Image::new(4, 2, Channels::One, sites.to_vec()).unwrap();
    Value::Raw(Mosaic::new(pattern, bits, sites).unwrap())
}

/// One of each value the pipeline has on the host: each kind, pattern and count of
/// channels; rows packed and padded; and the camera's frame.
fn every_value() -> Vec<Value> {
    let table: Table = serde_json::from_value(json!({ "name": "Größe", "list": [1, 2] })).unwrap();
    vec![
        camera_frame(),
        mosaic(BayerPattern::Rggb, 16, [0_u16, 1, 2, 3, 65_535, 5, 6, 7]),
        mosaic(BayerPattern::Grbg, 10, [1_u16, 1_023, 2, 3, 4, 5, 6, 7]),
        mosaic(BayerPattern::Gbrg, 8, [0_u8, 255, 2, 3, 4, 5, 6, 7]),
        mosaic(BayerPattern::Bggr, 4, [0_u8, 15, 2, 3, 4, 5, 6, 7]),
        Image::new(2, 2, Channels::One, vec![0_u8, 7, 200, 255])
            .unwrap()
            .into(),
        Image::new(2, 1, Channels::Three, (1..=6).collect::<Vec<u8>>())
            .unwrap()
            .into(),
        Image::new(1, 2, Channels::Four, vec![9_u8; 8])
            .unwrap()
            .into(),
        Image::new(1, 3, Channels::One, vec![0_u16, 30_000, 65_535])
            .unwrap()
            .into(),
        Image::new(2, 1, Channels::Three, vec![1_u16, 2, 3, 4, 5, 6])
            .unwrap()
            .into(),
        Image::new(1, 1, Channels::Four, vec![-1.5_f32, 0.0, 0.25, f32::MAX])
            .unwrap()
            .into(),
        Image::new(1, 1, Channels::One, vec![f32::MIN_POSITIVE])
            .unwrap()
            .into(),
        // Rows padded, as a crop or a device leaves them; the last row's padding left off.
        Image::with_stride(2, 2, Channels::One, 3, vec![1_u16, 2, 99, 3, 4])
            .unwrap()
            .into(),
        Image::with_stride(
            1,
            2,
            Channels::Three,
            4,
            vec![0.5_f32, 1.0, 1.5, 9.0, 2.0, 2.5, 3.0],
        )
        .unwrap()
        .into(),
        Value::Mask(Mask::from_fn(3, 2, |x, y| x > y).unwrap()),
        Value::Scalar(-2.75),
        Value::Table(table),
        Value::Table(Table::new()),
        Encoded::new(Encoding::Jpeg, vec![0xff, 0xd8, 0x00, 0xff, 0xd9]).into(),
    ]
}

/// A GPU's buffer, as a test has one.
#[derive(Debug)]
struct OnGpu;

impl DeviceBuffer for OnGpu {
    fn device(&self) -> &str {
        "test:0"
    }

    fn bytes(&self) -> usize {
        4
    }
}

#[test]
fn every_value_on_the_host_crosses_a_librarys_step_both_ways() {
    let echo = echo();
    let mut copy = step(&echo, "echo.copy");
    let every = every_value();
    assert_eq!(run(copy.as_mut(), &every).unwrap(), every);
    // Again, on the same step; and no inputs, no outputs.
    assert_eq!(run(copy.as_mut(), &every).unwrap(), every);
    assert!(run(copy.as_mut(), &[]).unwrap().is_empty());
    // A value on a GPU is refused before the library sees it.
    let image = Image::filled(2, 2, Channels::One, 0_u8).unwrap();
    let on_gpu = Value::from(DeviceValue::new(image.raster(), 2, Arc::new(OnGpu)).unwrap());
    let e = run(copy.as_mut(), &[Value::Scalar(1.0), on_gpu]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        "input 1: it is on a GPU, and ABI 1 carries values on the host"
    );
}

/// The recipe of the camera's frame and an image inverted, beside the stock nodes.
fn inverting() -> serde_json::Value {
    json!({
        "name": "a frame and an image inverted",
        "inputs": {
            "frame": { "kind": "raw" },
            "image": { "kind": "image", "channels": 3, "sample": "u16" }
        },
        "nodes": [
            { "id": "raw", "node": "echo.invert_raw", "inputs": { "raw": "frame" } },
            { "id": "crop", "node": "tetera.crop", "inputs": { "image": "image" },
              "parameters": { "x": 1, "y": 0, "width": 2, "height": 2 } },
            { "id": "invert", "node": "echo.invert", "inputs": { "image": "crop.image" } },
            { "id": "stats", "node": "tetera.statistics", "inputs": { "image": "invert.image" } }
        ],
        "outputs": { "frame": "raw.raw", "image": "invert.image", "stats": "stats.table" }
    })
}

/// The inputs of [`inverting`]: the camera's frame, and a 3 × 2 image of RGB.
fn to_invert() -> BTreeMap<String, Value> {
    let rgb: Vec<u16> = (0..18).map(|i| i * 1_000).collect();
    let image = Image::new(3, 2, Channels::Three, rgb).unwrap();
    BTreeMap::from([
        ("frame".to_owned(), camera_frame()),
        ("image".to_owned(), image.into()),
    ])
}

/// `value`'s sites, of a mosaic of 16-bit words.
fn sites(value: &Value) -> &Image<u16> {
    match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U16(sites) => sites,
            Sites::U8(_) => panic!("16-bit sites"),
        },
        other => panic!("a mosaic: {other:?}"),
    }
}

#[test]
fn a_librarys_node_inverts_a_cameras_frame_in_a_pipeline_and_its_output_is_the_hosts() {
    let mut plan = plan(&echo(), &inverting());
    let inputs = to_invert();
    let run = plan.run(inputs.clone()).unwrap();
    // The frame, each site 4,095 less it, as the camera's mosaic was.
    let Value::Raw(inverted) = &run.outputs["frame"] else {
        panic!("a mosaic");
    };
    assert_eq!(
        (inverted.pattern(), inverted.significant_bits()),
        (BayerPattern::Rggb, 12)
    );
    let (given, inverted) = (sites(&inputs["frame"]), sites(&run.outputs["frame"]));
    assert_eq!((inverted.width(), inverted.height()), (1_600, 1_200));
    let all = given.rows().zip(inverted.rows());
    assert!(
        all.flat_map(|(a, b)| a.iter().zip(b))
            .all(|(a, b)| a + b == 4_095)
    );
    // Its samples are a buffer the host made, live: the library's own are its allocator's.
    assert!(the_hosts(inverted.samples().as_ptr().cast()));
    // The image, cropped by the stock node, inverted by the library's, and measured.
    let expected: Vec<u16> = [3, 4, 5, 6, 7, 8, 12, 13, 14, 15, 16, 17]
        .iter()
        .map(|i| 65_535 - i * 1_000)
        .collect();
    let expected: Value = Image::new(2, 2, Channels::Three, expected).unwrap().into();
    assert_eq!(run.outputs["image"], expected);
    let Value::Table(stats) = &run.outputs["stats"] else {
        panic!("a table");
    };
    assert_eq!(stats["pixels"], json!(4));
    // Run again, the same.
    let again = plan.run(inputs).unwrap();
    assert_eq!(again.outputs, run.outputs);
}

#[test]
fn a_node_run_in_a_dll_gives_what_the_same_node_gives_built_in() {
    let (dll, built_in) = (echo(), echo_built_in());
    for id in ext_fixture_echo::NODES {
        let v1 = Version::new(1, 0, 0);
        let (a, b) = (dll.nodes().get(id, &v1), built_in.nodes().get(id, &v1));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(a.item.descriptor(), b.item.descriptor(), "{id}");
    }
    // In a pipeline.
    let (mut a, mut b) = (plan(&dll, &inverting()), plan(&built_in, &inverting()));
    let (a, b) = (a.run(to_invert()).unwrap(), b.run(to_invert()).unwrap());
    assert_eq!(a.outputs, b.outputs);
    // And each node alone, on what it takes.
    let every = every_value();
    let images: Vec<Value> = (every.iter())
        .filter(|v| {
            matches!(
                v,
                Value::Image(AnyImage::U8(_) | AnyImage::U16(_) | AnyImage::F32(_))
            )
        })
        .cloned()
        .collect();
    let raws: Vec<Value> = (every.iter())
        .filter(|v| matches!(v, Value::Raw(_)))
        .cloned()
        .collect();
    for (id, inputs) in [
        ("echo.copy", vec![every]),
        ("echo.invert", images.into_iter().map(|v| vec![v]).collect()),
        (
            "echo.invert_raw",
            raws.into_iter().map(|v| vec![v]).collect(),
        ),
        ("echo.count", vec![vec![]; 3]),
    ] {
        let (mut a, mut b) = (step(&dll, id), step(&built_in, id));
        for inputs in inputs {
            let (from_dll, built_in) = (run(a.as_mut(), &inputs), run(b.as_mut(), &inputs));
            assert_eq!(from_dll.unwrap(), built_in.unwrap(), "{id}");
        }
    }
}

#[test]
fn a_step_keeps_its_state_between_runs_and_each_step_its_own() {
    let echo = echo();
    let (mut first, mut second) = (step(&echo, "echo.count"), step(&echo, "echo.count"));
    for n in 1..=3 {
        assert_eq!(
            run(first.as_mut(), &[]).unwrap(),
            [Value::Scalar(f64::from(n))]
        );
    }
    assert_eq!(run(second.as_mut(), &[]).unwrap(), [Value::Scalar(1.0)]);
}

#[test]
fn a_librarys_step_that_keeps_what_it_is_lent_fails_each_run_and_the_server_goes_on() {
    let leak = from_its_dll(
        "ext-fixture-leak",
        about("org.example.leak"),
        &["leak.keep"],
    );
    let recipe = json!({
        "name": "kept",
        "inputs": { "image": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [{ "id": "keep", "node": "leak.keep", "inputs": { "image": "image" } }],
        "outputs": { "image": "keep.image" }
    });
    let mut kept = plan(&leak, &recipe);
    let image: Value = Image::filled(4, 4, Channels::One, 7_u8).unwrap().into();
    let inputs = BTreeMap::from([("image".to_owned(), image.clone())]);
    for _ in 0..2 {
        let e = kept.run(inputs.clone()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal);
        assert!(
            e.to_string().ends_with(
                "it kept input 0 past its call: a step keeps a copy of what it is lent, never \
                 the value"
            ),
            "{e}"
        );
    }
    // And the server goes on: the stock nodes, and another library's, run.
    let mut copied = plan(
        &echo(),
        &json!({
            "name": "after",
            "inputs": { "image": { "kind": "image", "channels": 1, "sample": "u8" } },
            "nodes": [{ "id": "copy", "node": "echo.copy", "inputs": { "image": "image" } }],
            "outputs": { "image": "copy.image" }
        }),
    );
    assert_eq!(copied.run(inputs).unwrap().outputs["image"], image);
}
