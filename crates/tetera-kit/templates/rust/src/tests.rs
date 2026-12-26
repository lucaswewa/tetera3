//! The extension, run without the server: what it registers; the node as `run_once` runs one,
//! its inputs and outputs held to its descriptor; and the workflow on the fakes of
//! `tetera-workflow-api`, whose camera exposes each frame on a clock that the test moves.

use super::*;
use tetera_ext_api::core::ErrorKind;
use tetera_ext_api::job::JobState;
use tetera_ext_api::node::Channels;
use tetera_ext_api::node::node::run_once;
use tetera_ext_api::serde_json::json;
use tetera_ext_api::workflow::fake::{FakeInstrument, WAIT as NET};

#[test]
fn it_registers_what_its_manifest_provides() {
    let mut registrar = Registrar::new();
    let about = About::new(ID, NAME, VERSION);
    registrar
        .install(&extension::from_fn(about, register))
        .unwrap();
    assert!(registrar.nodes().find(NODE, None).is_ok());
    assert!(registrar.workflows().get(WORKFLOW).is_some());
}

/// `inputs` multiplied with `parameters`, on the CPU.
fn gain(parameters: serde_json::Value, inputs: &[&Value]) -> Result<Vec<Value>> {
    run_once(&Gain, &parameters, &node::Context::cpu(), inputs)
}

/// An image of one channel, `width` pixels across, of `samples`.
fn image<T: Sample>(width: u32, samples: Vec<T>) -> Value
where
    AnyImage: From<Image<T>>,
{
    let height = (samples.len() / width as usize) as u32;
    Value::from(Image::new(width, height, Channels::One, samples).unwrap())
}

#[test]
fn each_sample_is_multiplied_its_type_kept() {
    let u8s = image(2, vec![0u8, 10, 100, 200]);
    let out = gain(json!({}), &[&u8s]).unwrap();
    assert_eq!(
        out,
        [image(2, vec![0u8, 20, 200, 255])],
        "by 2, at most 255"
    );

    let u16s = image(2, vec![0u16, 1_000, 4_095, 40_000]);
    let out = gain(json!({"gain": 0.5}), &[&u16s]).unwrap();
    assert_eq!(out, [image(2, vec![0u16, 500, 2_048, 20_000])]);

    let floats = image(1, vec![0.25f32, -1.0]);
    let out = gain(json!({"gain": 4.0}), &[&floats]).unwrap();
    assert_eq!(out, [image(1, vec![1.0f32, -4.0])]);
}

#[test]
fn a_gain_below_0_is_refused_before_any_image() {
    let why = gain(json!({"gain": -1.0}), &[&image(1, vec![0u8])]).unwrap_err();
    assert_eq!(why.kind(), ErrorKind::InvalidArgument, "{why}");
}

#[test]
fn the_node_may_run_in_the_live_view_on_one_image() {
    let descriptor = Gain.descriptor();
    assert!(descriptor.live, "it may run live");
    let types = |ports: &[PortSpec]| ports.iter().map(|p| p.ty).collect::<Vec<_>>();
    assert_eq!(types(&descriptor.inputs), [PortType::ANY_IMAGE]);
    assert_eq!(types(&descriptor.outputs), [PortType::ANY_IMAGE]);
}

/// `json`, an object, as settings.
fn values(json: serde_json::Value) -> Values {
    match json {
        serde_json::Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

#[test]
fn a_walk_takes_a_frame_at_each_step_into_a_dataset_and_goes_back() {
    let bench = FakeInstrument::new();
    bench.add(Arc::new(Walk::new().unwrap()));
    let settings = values(json!({"frames": 3, "step_um": 5.0}));
    let job = bench.submit(bench.request(WORKFLOW).with_settings(settings));
    let job = job.unwrap();
    for _ in 0..3 {
        // Each frame takes its exposure on the clock, which moves only when this moves it.
        assert!(bench.clock.wait_for_waiters(1, NET), "a frame is exposing");
        bench.clock.advance(bench.camera.config().exposure);
    }
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let result = ended.result.expect("a result");
    let output: WalkOutput = serde_json::from_value(result.output).unwrap();
    assert_eq!(output.frames, 3);
    let back = bench.stage.reading().unwrap().position;
    assert_eq!(back.x, Um(0.0), "back where it began");
}

#[test]
fn the_walks_settings_have_their_unit_in_its_panel_not_their_schema() {
    let walk = Walk::new().unwrap();
    let panel = serde_json::to_string(&walk.descriptor().panel).unwrap();
    assert!(panel.contains(r#""unit":"µm""#), "{panel}");
    let schema = serde_json::to_string(walk.settings().schema()).unwrap();
    assert!(!schema.contains(r#""unit""#), "{schema}");
}
