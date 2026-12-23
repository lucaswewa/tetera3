//! The default preview recipe: it plans live, for each kind of frame a session shows, and
//! runs to a JPEG of the preview's size; it refuses what it can't show. And on a CUDA device
//! (`TETERA_CUDA=1`), live on the simulated camera's full frame, it gives what it gives on
//! the CPU, bit for bit, the frame copied up once and the preview down once.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use tetera_compute::cuda_or_skip;
use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
use tetera_ext_api::core::{Cancel, Clock, ManualClock};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
use tetera_node_api::{Channels, Value};
use tetera_nodes_stock::preview::{self, INPUT, OUTPUT, PREVIEW, recipe};
use tetera_pipeline::{Live, Where};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};

/// What a test waits for at most before it fails, in the host's time: a safety net.
const NET: Duration = Duration::from_secs(60);

/// The simulated camera's frame: 12 bits of RGGB.
const SIM: PixelFormat = PixelFormat::Bayer16 {
    pattern: BayerPattern::Rggb,
    significant_bits: 12,
};

/// The ids of `recipe`'s nodes, in order.
fn ids(recipe: &tetera_node_api::Recipe) -> Vec<&str> {
    recipe.nodes.iter().map(|n| n.id.as_str()).collect()
}

#[test]
fn the_default_preview_recipe_is_the_simulated_cameras_and_reads_back() {
    let default = preview::default_recipe();
    assert_eq!(recipe(SIM, (960, 720), 1, 80).unwrap(), default);
    assert_eq!(ids(&default), ["bin", "rgb", "fit", "display", "jpeg"]);
    assert_eq!(default.inputs.keys().collect::<Vec<_>>(), [INPUT]);
    assert_eq!(default.outputs.keys().collect::<Vec<_>>(), [OUTPUT]);
    let again = tetera_node_api::Recipe::from_json(&default.to_json()).unwrap();
    assert_eq!(again, default);
    assert!(PREVIEW.contains("\"tetera.demosaic\""));
    // A mosaic carries its pattern, so a recipe is the same whatever the camera's is.
    for pattern in [BayerPattern::Grbg, BayerPattern::Gbrg, BayerPattern::Bggr] {
        let format = PixelFormat::Bayer16 {
            pattern,
            significant_bits: 12,
        };
        assert_eq!(
            recipe(format, (960, 720), 1, 80).unwrap(),
            default,
            "{pattern:?}"
        );
    }
}

#[test]
fn the_node_apis_example_preview_recipe_plans_and_runs_on_the_stock_nodes() {
    let example = include_str!("../../tetera-node-api/schema/examples/preview.json");
    let example = tetera_node_api::Recipe::from_json(example).unwrap();
    let mut plan = engine(None).plan(&example, live()).unwrap();
    let raw = Value::Raw(mosaic(64, 48, BayerPattern::Rggb, 12));
    let run = plan.run(inputs([("raw", raw)])).unwrap();
    assert_eq!(jpeg_size(jpeg_of(&run.outputs)), (1280, 960));
}

#[test]
fn the_preview_recipe_runs_live_for_each_kind_of_frame_to_a_jpeg_of_its_size() {
    let engine = engine(None);
    let pattern = BayerPattern::Grbg;
    let frames: [(PixelFormat, Value, &[&str]); 6] = [
        (
            PixelFormat::Bayer8 { pattern },
            Value::Raw(mosaic8(64, 48, pattern)),
            &["bin", "rgb", "fit", "display", "jpeg"],
        ),
        (
            PixelFormat::Bayer16 {
                pattern,
                significant_bits: 10,
            },
            Value::Raw(mosaic(64, 48, pattern, 10)),
            &["bin", "rgb", "fit", "display", "jpeg"],
        ),
        (
            PixelFormat::Mono8,
            bytes(64, 48, Channels::One).into(),
            &["fit", "jpeg"],
        ),
        (
            PixelFormat::Rgb8,
            bytes(64, 48, Channels::Three).into(),
            &["fit", "jpeg"],
        ),
        (
            PixelFormat::Mono16 {
                significant_bits: 12,
            },
            words(64, 48, Channels::One, 12).into(),
            &["fit", "display", "jpeg"],
        ),
        (
            PixelFormat::Rgb16,
            words(64, 48, Channels::Three, 16).into(),
            &["fit", "display", "jpeg"],
        ),
    ];
    for (format, frame, nodes) in frames {
        let made = recipe(format, (40, 30), 2, 70).unwrap();
        assert_eq!(ids(&made), nodes, "{format:?}");
        let mut plan = engine.plan(&made, live()).unwrap();
        let run = plan.run(inputs([(INPUT, frame)])).unwrap();
        assert_eq!(jpeg_size(jpeg_of(&run.outputs)), (40, 30), "{format:?}");
    }
    // Words are shown to their full scale.
    let ten = PixelFormat::Bayer16 {
        pattern,
        significant_bits: 10,
    };
    let made = recipe(ten, (40, 30), 1, 70).unwrap();
    let display = made.nodes.iter().find(|n| n.id == "display").unwrap();
    assert_eq!(
        display.parameters["levels"],
        serde_json::json!([{"black": 0, "white": 1023}])
    );
}

#[test]
fn the_preview_recipe_refuses_what_it_cant_show() {
    let cases = [
        (recipe(PixelFormat::Rgba8, (40, 30), 1, 80), "not Rgba8"),
        (
            recipe(PixelFormat::PlanarF32 { planes: 1 }, (40, 30), 1, 80),
            "not PlanarF32",
        ),
        (recipe(SIM, (0, 30), 1, 80), "at least 1 × 1, not 0 × 30"),
        (recipe(SIM, (40, 30), 0, 80), "1 to 4, not 0"),
        (recipe(SIM, (40, 30), 5, 80), "1 to 4, not 5"),
        (recipe(SIM, (40, 30), 1, 0), "1 to 100, not 0"),
        (recipe(SIM, (40, 30), 1, 101), "1 to 100, not 101"),
        (
            recipe(
                PixelFormat::Mono16 {
                    significant_bits: 17,
                },
                (40, 30),
                1,
                80,
            ),
            "1 to 16 bits, not 17",
        ),
    ];
    for (made, said) in cases {
        let e = made.expect_err(said);
        assert!(e.message().contains(said), "{e}");
    }
}

/// The simulated camera's full frame, at its defaults: the clock stepped through its
/// exposure and read-out.
fn full_frame() -> Value {
    let clock = ManualClock::default();
    let on: Arc<dyn Clock> = Arc::new(clock.clone());
    let stage = Arc::new(FakeStage::new(on.clone(), Pace::Instant));
    let camera = VirtualCamera::new(on, Rig::stage(stage), &SimCameraSettings::default()).unwrap();
    let span = camera.timing().unwrap().span();
    let frame = std::thread::scope(|s| {
        let shot = s.spawn(|| camera.snap(NET, &Cancel::new()));
        assert!(clock.wait_for_waiters(1, NET), "a snap waits on its clock");
        clock.advance(span);
        shot.join().expect("the snap").expect("a frame")
    });
    assert_eq!(frame.layout().format, SIM, "the camera's defaults");
    Value::from_frame(&frame).unwrap()
}

#[test]
fn the_preview_recipe_runs_live_on_the_simulated_cameras_full_frame_on_a_cuda_device() {
    let gpu = cuda_or_skip!();
    let frame = full_frame();
    let Value::Raw(raw) = &frame else {
        panic!("a mosaic, not {frame:?}");
    };
    assert_eq!((raw.raster().width, raw.raster().height), (1600, 1200));
    let engine = engine(Some(Arc::new(gpu.clone())));
    let preview = preview::default_recipe();
    let mut on_cpu = engine.plan(&preview, live().on_cpu()).unwrap();
    let expected = on_cpu.run(inputs([(INPUT, frame.clone())])).unwrap();
    assert_eq!(jpeg_size(jpeg_of(&expected.outputs)), (960, 720));
    let budget = Arc::new(gpu.budgets().reserve("p1.14 preview", 256 << 20).unwrap());
    let plan = engine
        .plan(&preview, live().within(budget.clone()))
        .unwrap();
    use Where::{Cpu, Gpu};
    assert_eq!(
        plan.placement(),
        [
            ("bin", Gpu),
            ("rgb", Gpu),
            ("fit", Gpu),
            ("display", Gpu),
            ("jpeg", Cpu)
        ]
    );
    let (send, delivered) = mpsc::channel();
    let live = Live::start(plan, INPUT, move |delivery| {
        let _ = send.send(delivery);
    })
    .unwrap();
    for n in 1..=3 {
        let dropped = live.offer(frame.clone()).unwrap();
        assert!(!dropped, "frame {n} found none waiting");
        let delivery = delivered.recv_timeout(NET).expect("a delivery");
        assert_eq!((delivery.input, delivery.dropped), (n, 0));
        let run = delivery.result.unwrap();
        assert_eq!(run.outputs, expected.outputs, "frame {n}, bit for bit");
        let copies = run.report.copies;
        assert_eq!((copies.uploads, copies.downloads), (1, 1));
        assert_eq!(copies.bytes, 1600 * 1200 * 2 + 960 * 720 * 3);
    }
    let (_, stats) = live.stop().unwrap();
    assert_eq!(
        (stats.offered, stats.ran, stats.failed, stats.dropped),
        (3, 3, 0, 0)
    );
    assert_eq!(budget.used(), 0, "every grant let go");
}

#[test]
fn the_preview_recipe_gives_on_a_cuda_device_what_it_gives_on_the_cpu_for_each_kind_of_frame() {
    let gpu = cuda_or_skip!();
    let engine = engine(Some(Arc::new(gpu)));
    let pattern = BayerPattern::Bggr;
    let frames: [(PixelFormat, Value); 5] = [
        (
            PixelFormat::Bayer8 { pattern },
            Value::Raw(mosaic8(250, 190, pattern)),
        ),
        (
            PixelFormat::Bayer16 {
                pattern,
                significant_bits: 14,
            },
            Value::Raw(mosaic(250, 190, pattern, 14)),
        ),
        (PixelFormat::Rgb8, bytes(250, 190, Channels::Three).into()),
        (
            PixelFormat::Mono16 {
                significant_bits: 12,
            },
            words(250, 190, Channels::One, 12).into(),
        ),
        (
            PixelFormat::Rgb16,
            words(250, 190, Channels::Three, 16).into(),
        ),
    ];
    for (format, frame) in frames {
        for bin in [1, 2, 3] {
            let made = recipe(format, (97, 61), bin, 85).unwrap();
            let mut on_gpu = engine.plan(&made, live()).unwrap();
            let mut on_cpu = engine.plan(&made, live().on_cpu()).unwrap();
            let gpu_run = on_gpu.run(inputs([(INPUT, frame.clone())])).unwrap();
            let cpu_run = on_cpu.run(inputs([(INPUT, frame.clone())])).unwrap();
            assert_eq!(
                gpu_run.outputs, cpu_run.outputs,
                "{format:?}, binned by {bin}"
            );
            assert_eq!(jpeg_size(jpeg_of(&gpu_run.outputs)), (97, 61));
        }
    }
}
