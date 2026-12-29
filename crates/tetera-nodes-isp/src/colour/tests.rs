//! The colour's nodes on the HAL's fake camera: each part on while it is in the current set,
//! and off once taken out, the other staying on; their sums, clamped to full scale; what
//! passes through; and their parameters' refusals.

use super::*;
use serde_json::json;
use tetera_ext_api::core::frame::BayerPattern;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::node::Context;
use tetera_ext_api::node::node::run_once;
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::{Device, Devices};
use tetera_store::calibration::{ColourMatrix, Measurement, Part};

/// The ISP over sets in memory, attached to a fake colour camera.
fn attached(name: &str) -> (Arc<Isp>, Arc<FakeCamera>) {
    let folder = std::env::temp_dir().join(format!("tetera-isp-colour-{name}"));
    let settings = Arc::new(MemorySettings::new());
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let sets = tetera_store::calibration::open(&folder, settings, clock.clone()).unwrap();
    let isp = Arc::new(Isp::new(sets));
    let camera = Arc::new(FakeCamera::new(clock, 30.0));
    isp.attach(&Devices::new().with(Device::Camera(camera.clone())));
    (isp, camera)
}

/// `measurement` recorded into the camera's set.
fn record(isp: &Isp, measurement: Measurement) {
    let now = isp.now().expect("attached");
    isp.calibrations()
        .record(&now.setup, measurement, 10)
        .unwrap();
}

/// `part` taken out of the camera's set.
fn take_out(isp: &Isp, part: Part) {
    let now = isp.now().expect("attached");
    isp.calibrations().take_out(&now.setup, part, 10).unwrap();
}

/// `frame` through `which`, of `params`, on the CPU: its outputs.
fn run(isp: &Arc<Isp>, which: Which, params: serde_json::Value, frame: &Value) -> Vec<Value> {
    let node = ColourNode {
        isp: isp.clone(),
        which,
    };
    run_once(&node, &params, &Context::cpu(), &[frame]).unwrap()
}

/// An RGGB mosaic of 12 bits, 4 × 2.
fn mosaic(sites: [u16; 8]) -> Value {
    let sites = Image::new(4, 2, Channels::One, sites.to_vec()).unwrap();
    Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites)).unwrap())
}

/// A word image of `channels`.
fn words(width: u32, channels: Channels, samples: &[u16]) -> Value {
    Image::new(width, 1, channels, samples.to_vec())
        .unwrap()
        .into()
}

/// The matrix that keeps grey grey and pushes each colour from the others.
const PUSH: [[f64; 3]; 3] = [
    [1.5, -0.25, -0.25],
    [-0.25, 1.5, -0.25],
    [-0.25, -0.25, 1.5],
];

#[test]
fn the_white_balance_is_on_while_it_is_in_the_set_and_off_once_taken_out() {
    let (isp, _camera) = attached("balance");
    let frame = mosaic([100, 200, 3_000, 400, 500, 600, 700, 800]);
    assert_eq!(run(&isp, Which::Balance, json!({}), &frame)[0], frame);
    record(&isp, Measurement::WhiteBalance([2.0, 1.0, 1.5], json!({})));
    record(
        &isp,
        Measurement::ColourMatrix(
            ColourMatrix {
                matrix: PUSH,
                white_balance: [2.0, 1.0, 1.5],
            },
            json!({}),
        ),
    );
    // Red gained twice, clamped to 12 bits; the greens as they were; blue half as much again.
    let balanced = mosaic([200, 200, 4_095, 400, 500, 900, 700, 1_200]);
    assert_eq!(run(&isp, Which::Balance, json!({}), &frame), [balanced]);
    // The same on an image: and its second output, the image as it came.
    let image = words(2, Channels::Three, &[1_000, 1_000, 1_000, 40_000, 7, 3]);
    let out = run(
        &isp,
        Which::BalanceImage,
        json!({"significant_bits": 16}),
        &image,
    );
    let gained = words(2, Channels::Three, &[2_000, 1_000, 1_500, 65_535, 7, 5]);
    assert_eq!(out, [gained, image.clone()]);
    // Taken out, it passes its frames through, and the matrix stays on.
    take_out(&isp, Part::WhiteBalance);
    assert_eq!(run(&isp, Which::Balance, json!({}), &frame)[0], frame);
    let out = run(&isp, Which::BalanceImage, json!({}), &image);
    assert_eq!(out[0], image);
    let grey = words(1, Channels::Three, &[1_000, 1_000, 1_000]);
    assert_eq!(
        run(&isp, Which::Matrix, json!({}), &grey)[0],
        grey,
        "grey kept"
    );
    let red = words(1, Channels::Three, &[1_000, 200, 200]);
    let pushed = words(1, Channels::Three, &[1_400, 0, 0]);
    assert_eq!(run(&isp, Which::Matrix, json!({}), &red)[0], pushed);
}

#[test]
fn the_colour_matrix_clamps_to_its_bits_and_passes_grey_and_mosaics_through() {
    let (isp, _camera) = attached("matrix");
    let red = words(1, Channels::Three, &[4_000, 0, 0]);
    assert_eq!(
        run(&isp, Which::Matrix, json!({}), &red)[0],
        red,
        "none yet"
    );
    let matrix = ColourMatrix {
        matrix: PUSH,
        white_balance: [1.0; 3],
    };
    record(&isp, Measurement::ColourMatrix(matrix, json!({})));
    // 6,000 clamped to 12 bits' 4,095, and below 0 to 0.
    let clamped = words(1, Channels::Three, &[4_095, 0, 0]);
    let out = run(&isp, Which::Matrix, json!({"significant_bits": 12}), &red);
    assert_eq!(out, [clamped, red.clone()]);
    let bytes: Value = Image::new(1, 1, Channels::Three, vec![200u8, 40, 40])
        .unwrap()
        .into();
    let pushed: Value = Image::new(1, 1, Channels::Three, vec![255u8, 0, 0])
        .unwrap()
        .into();
    assert_eq!(run(&isp, Which::Matrix, json!({}), &bytes)[0], pushed);
    // A grey image has no colour to correct, and the white balance gains no grey either.
    let grey = words(3, Channels::One, &[10, 20, 30]);
    assert_eq!(run(&isp, Which::Matrix, json!({}), &grey)[0], grey);
    record(&isp, Measurement::WhiteBalance([2.0, 1.0, 1.5], json!({})));
    assert_eq!(run(&isp, Which::BalanceImage, json!({}), &grey)[0], grey);
    // Taken out, it is off.
    take_out(&isp, Part::ColourMatrix);
    assert_eq!(run(&isp, Which::Matrix, json!({}), &red)[0], red);
}

#[test]
fn an_image_nodes_bits_are_1_to_16() {
    let (isp, _camera) = attached("bits");
    for which in [Which::BalanceImage, Which::Matrix] {
        for bits in [0, 17] {
            let node = ColourNode {
                isp: isp.clone(),
                which,
            };
            let Err(refused) = node.prepare(&json!({"significant_bits": bits})) else {
                panic!("{bits} bits taken");
            };
            assert!(refused.message().contains("1 to 16 bits"), "{refused}");
        }
    }
    let node = ColourNode {
        isp: isp.clone(),
        which: Which::Balance,
    };
    assert!(
        node.prepare(&json!({"significant_bits": 12})).is_err(),
        "a mosaic has its own"
    );
}

#[test]
fn a_frame_passes_through_until_the_isp_is_attached() {
    let folder = std::env::temp_dir().join("tetera-isp-colour-unattached");
    let settings = Arc::new(MemorySettings::new());
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let isp = Arc::new(Isp::new(
        tetera_store::calibration::open(&folder, settings, clock).unwrap(),
    ));
    let frame = mosaic([1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(run(&isp, Which::Balance, json!({}), &frame), [frame]);
}
