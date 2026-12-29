//! The denoising nodes on the HAL's fakes: the temporal mean's window, started again as the
//! camera is set otherwise, as the stage moves, and on a frame of another size, each frame as
//! it came while the stage moves; the bilateral filter's full scale, the camera's or its
//! node's; and their parameters' refusals.

use super::*;
use serde_json::json;
use std::time::Duration;
use tetera_ext_api::core::geometry::StagePos;
use tetera_ext_api::core::{Clock, ManualClock, Um};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::{FakeCamera, FakeStage, Pace};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::node::node::{pointer_of, run_once};
use tetera_ext_api::node::{Channels, Context as NodeContext};
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::{Device, Devices};

/// The ISP over sets in memory, attached to a fake colour camera of 12 bits on a fake stage
/// whose moves take their time on `clock`.
fn attached(name: &str, clock: &ManualClock) -> (Arc<Isp>, Arc<FakeCamera>, Arc<FakeStage>) {
    let folder = std::env::temp_dir().join(format!("tetera-isp-denoise-{name}"));
    let time: Arc<dyn Clock> = Arc::new(clock.clone());
    let settings = Arc::new(MemorySettings::new());
    let sets = tetera_store::calibration::open(&folder, settings, time.clone()).unwrap();
    let isp = Arc::new(Isp::new(sets));
    let camera = Arc::new(FakeCamera::new(time.clone(), 30.0));
    let stage = Arc::new(FakeStage::new(time, Pace::Timed));
    let devices = Devices::new()
        .with(Device::Camera(camera.clone()))
        .with(Device::Stage(stage.clone()));
    isp.attach(&devices);
    (isp, camera, stage)
}

/// A grey image of words, `width` × 1.
fn grey(samples: &[u16]) -> Value {
    Image::new(samples.len() as u32, 1, Channels::One, samples.to_vec())
        .unwrap()
        .into()
}

#[test]
fn the_temporal_mean_starts_again_as_the_camera_is_set_or_the_stage_moves() {
    let clock = ManualClock::default();
    let (isp, camera, stage) = attached("temporal", &clock);
    let node = TemporalNode { isp: isp.clone() };
    let mut step = node.prepare(&json!({"window": 2})).unwrap();
    let cpu = NodeContext::cpu();
    let mut push = |frame: &Value| step.run(&cpu, &[frame]).unwrap().remove(0);
    assert_eq!(push(&grey(&[10, 100])), grey(&[10, 100]));
    assert_eq!(push(&grey(&[21, 100])), grey(&[16, 100]), "rounded");
    assert_eq!(push(&grey(&[30, 200])), grey(&[26, 150]), "its window of 2");
    // The camera set otherwise: started again.
    let mut config = camera.config();
    config.exposure += Duration::from_millis(5);
    camera.configure(&config).unwrap();
    assert_eq!(push(&grey(&[50, 50])), grey(&[50, 50]));
    assert_eq!(push(&grey(&[60, 60])), grey(&[55, 55]));
    // A frame of another size: started again.
    assert_eq!(push(&grey(&[7])), grey(&[7]));
    // While the stage moves, each frame as it came; once still where it went, started again.
    let seen = isp.stage();
    assert!(seen.still);
    stage
        .move_to(StagePos::new(Um(500.0), Um(0.0), Um(0.0)), None)
        .unwrap();
    assert!(!isp.stage().still, "moving");
    assert_eq!(push(&grey(&[100])), grey(&[100]));
    assert_eq!(push(&grey(&[200])), grey(&[200]), "not averaged");
    clock.advance(Duration::from_secs(1));
    let reading = stage.reading().unwrap();
    assert_eq!(reading.position.x, Um(500.0));
    let after = isp.stage();
    assert!(after.still && after.changes > seen.changes, "{after:?}");
    assert_eq!(push(&grey(&[300])), grey(&[300]), "started again");
    assert_eq!(push(&grey(&[400])), grey(&[350]));
}

#[test]
fn the_temporal_mean_averages_bytes_and_words_and_refuses_what_isnt_an_image() {
    let clock = ManualClock::default();
    let (isp, _camera, _stage) = attached("temporal-kinds", &clock);
    let node = TemporalNode { isp };
    let mut step = node.prepare(&json!({})).unwrap();
    let cpu = NodeContext::cpu();
    let bytes = |v: u8| -> Value {
        Image::new(1, 1, Channels::Three, vec![v, 255, 1])
            .unwrap()
            .into()
    };
    for (v, mean) in [(0, 0), (4, 2), (8, 4), (12, 6), (16, 10)] {
        let out = step.run(&cpu, &[&bytes(v)]).unwrap().remove(0);
        assert_eq!(out, bytes(mean), "{WINDOW} frames at most");
    }
    let floats: Value = Image::new(1, 1, Channels::One, vec![0.5f32])
        .unwrap()
        .into();
    let refused = step.run(&cpu, &[&floats]).unwrap_err();
    assert!(refused.message().contains("bytes or words"), "{refused}");
    for window in [0, 65] {
        let Err(refused) = node.prepare(&json!({ "window": window })) else {
            panic!("a window of {window}");
        };
        assert!(refused.message().contains("1 to 64 frames"), "{refused}");
    }
}

#[test]
fn the_bilateral_filters_range_is_a_share_of_the_cameras_scale_or_its_nodes() {
    let clock = ManualClock::default();
    let (isp, _camera, _stage) = attached("bilateral", &clock);
    let node = BilateralNode { isp: isp.clone() };
    // A step of 500 in noise of 12-bit samples: 2 % of 4,095 is 82, so the step is kept.
    let mut samples = Vec::new();
    for y in 0..16u32 {
        for x in 0..16u32 {
            let noise = ((x * 7 + y * 13) % 9) as u16 * 4;
            samples.push(if x < 8 { 1_000 } else { 1_500 } + noise);
        }
    }
    let bytes: Vec<u8> = samples.iter().map(|v| (v >> 4) as u8).collect();
    let frame = Image::new(16, 16, Channels::One, samples).unwrap();
    let value: Value = frame.clone().into();
    let out = run_once(&node, &json!({}), &NodeContext::cpu(), &[&value]).unwrap();
    let filter = Bilateral::new(SIGMA_SPATIAL, SIGMA_RANGE * 4_095.0).unwrap();
    let kept = filtered(&filter, &frame).unwrap();
    assert_eq!(out[0], kept);
    // Told its samples carry all 16 bits, 2 % is 1,311: the step is smoothed across.
    let params = json!({"significant_bits": 16, "sigma_range": 0.02});
    let out = run_once(&node, &params, &NodeContext::cpu(), &[&value]).unwrap();
    let filter = Bilateral::new(SIGMA_SPATIAL, SIGMA_RANGE * 65_535.0).unwrap();
    let smoothed = filtered(&filter, &frame).unwrap();
    assert_eq!(out[0], smoothed);
    assert_ne!(kept, smoothed);
    // Bytes: of 8 bits, whatever the camera's.
    let bytes = Image::new(16, 16, Channels::One, bytes).unwrap();
    let value: Value = bytes.clone().into();
    let out = run_once(&node, &json!({}), &NodeContext::cpu(), &[&value]).unwrap();
    let filter = Bilateral::new(SIGMA_SPATIAL, SIGMA_RANGE * 255.0).unwrap();
    assert_eq!(out, [filtered(&filter, &bytes).unwrap()]);
}

#[test]
fn the_bilateral_filters_parameters_are_refused_each_said() {
    let clock = ManualClock::default();
    let (isp, _camera, _stage) = attached("bilateral-refused", &clock);
    let node = BilateralNode { isp };
    for (params, said) in [
        (json!({"sigma_spatial": 0.0}), "/sigma_spatial"),
        (json!({"sigma_spatial": 4.0}), "/sigma_spatial"),
        (json!({"sigma_range": 0.0}), "/sigma_range"),
        (json!({"sigma_range": 1.5}), "/sigma_range"),
        (json!({"significant_bits": 0}), "/significant_bits"),
    ] {
        let Err(refused) = node.prepare(&params) else {
            panic!("{params} taken");
        };
        assert_eq!(pointer_of(&refused), Some(said), "{params}: {refused}");
    }
    let mut step = node.prepare(&json!({})).unwrap();
    let small = grey(&[1, 2, 3]);
    let refused = step.run(&NodeContext::cpu(), &[&small]).unwrap_err();
    assert!(refused.message().contains("larger than that"), "{refused}");
}
