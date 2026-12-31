//! Through the test kit (P1.16): the workspace's own server, simulated, its live view
//! corrected by the current calibration set, and still with a node chosen for the live view
//! through `preview`'s `live_node` (P3.00's seam, ADR-0039, ADR-0045); the ISP's own nodes
//! no choice for the live view, so that no frame is corrected twice; `dark` refused on the
//! simulator, whose camera images in its own light, which no device of the instrument
//! switches off; and `flat` refused with the slide's specimen in the view, and taken once it
//! is off. In real time, on the simulated camera's own clock: every wait is for a
//! condition, the kit's net only catching what would otherwise hang.

use serde_json::{Value as Json, json};
use std::sync::Arc;
use tetera_client::mjpeg::Frames;
use tetera_ext_api::core::ManualClock;
use tetera_ext_api::node::{Channels, Image, Mosaic, Sites, Value};
use tetera_ext_api::ui::{MemorySettings, OwnerId, SettingsStore};
use tetera_nodes_isp::{Now, dark, flat};
use tetera_sim_camera::SimCameraSettings;
use tetera_store::calibration::{MasterDark, Measurement};
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// What a seed fails with.
type SeedError = Box<dyn std::error::Error + Send + Sync>;

/// The crop chosen for the live view: a corner of the preview.
const CORNER: (u32, u32) = (64, 48);

/// The simulated camera's set, seeded before the server starts, as its settings store and
/// its calibration folder keep it: a dark at full scale at every site, of the camera as it
/// starts, so that every frame less it is black.
fn seeded(root: &DataRoot) -> Result<(), SeedError> {
    let settings = SimCameraSettings::default();
    let capabilities = tetera_sim_camera::camera::capabilities(&settings);
    let config = capabilities.default_config();
    let now = Now::of(&capabilities, &config, None)?;
    let memory = Arc::new(MemorySettings::new());
    let clock = Arc::new(ManualClock::default());
    let sets = tetera_store::calibration::open(&root.calibration(), memory.clone(), clock)?;
    let tetera_ext_api::core::frame::PixelFormat::Bayer16 {
        pattern,
        significant_bits,
    } = config.format
    else {
        return Err(format!("the simulator starts in {:?}", config.format).into());
    };
    let (w, h) = (now.setup.width, now.setup.height);
    let full = (1u16 << significant_bits) - 1;
    let sites = Image::new(w, h, Channels::One, vec![full; (w * h) as usize])?;
    let pixels = Value::Raw(Mosaic::new(pattern, significant_bits, Sites::from(sites))?);
    let dark = MasterDark {
        exposure_ms: now.exposure_ms,
        gain: now.gain,
        pixels,
    };
    let darks = Measurement::Darks(vec![(dark, json!({}))]);
    sets.record(&now.setup, darks, 10)?;
    // The index, as the server's settings store keeps it: a file of its owner's name.
    let owner = OwnerId::new("calibration.sets")?;
    let stored = memory.load(&owner)?.ok_or("the index written")?;
    root.write(
        "settings/calibration.sets.json",
        serde_json::to_vec(&stored)?,
    )?;
    Ok(())
}

/// A JPEG's size, and its mean, of 255.
fn decoded(jpeg: &[u8]) -> ((u32, u32), f64) {
    let image = tetera_jpeg::decode(jpeg, 256 << 20).unwrap();
    let samples = image.samples();
    let mean = samples.iter().map(|v| f64::from(*v)).sum::<f64>() / samples.len() as f64;
    ((image.width(), image.height()), mean)
}

/// Waits for a part of `frames` of `size` that `fits`: those before it are of frames the
/// session made before what changed reached it. Its mean.
async fn part_of(frames: &mut Frames, size: (u32, u32), fits: impl Fn(f64) -> bool) -> f64 {
    let found = wait::within("a part that fits", NET, async {
        loop {
            let part = frames.next().await.unwrap().expect("the stream is open");
            let (of, mean) = decoded(&part);
            if of == size && fits(mean) {
                return mean;
            }
        }
    });
    found
        .await
        .unwrap_or_else(|e| panic!("no part of {size:?} fits: {e}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_view_is_corrected_by_the_current_set_with_a_node_chosen_for_it_too() {
    let server = Server::builder()
        .simulated()
        .seed(seeded)
        .start_async()
        .await
        .unwrap();
    let preview = server.client().thing("preview").await.unwrap();
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();
    // Each frame less a dark at full scale: black, from the first.
    let whole = (1_600, 1_200);
    let first = wait::within("the first part", NET, main.next())
        .await
        .unwrap();
    let (size, mean) = decoded(&first.unwrap().expect("the stream is open"));
    assert_eq!(size, whole);
    assert!(mean < 4.0, "black, not {mean}");

    // With a node chosen for the live view, the ISP's steps are still in the recipe it
    // goes into, before it.
    let (width, height) = CORNER;
    let crop = json!({"x": 0, "y": 0, "width": width, "height": height});
    let corner = json!({"node": "tetera.crop", "parameters": crop});
    preview.write("live_node", &corner).await.unwrap();
    let mean = part_of(&mut main, CORNER, |_| true).await;
    assert!(mean < 4.0, "black, not {mean}");

    // The ISP's own nodes are no choice for the live view: their steps are in its recipe
    // already.
    let nodes: Vec<Json> = preview.read("live_nodes").await.unwrap();
    assert!(
        nodes.iter().any(|n| n["node"] == "tetera.crop"),
        "{nodes:?}"
    );
    for id in [dark::NODE, dark::IMAGE_NODE, flat::NODE, flat::IMAGE_NODE] {
        assert!(!nodes.iter().any(|n| n["node"] == id), "{id} in {nodes:?}");
        let chosen = json!({"node": id, "parameters": {}});
        let refused = preview.write("live_node", &chosen).await.unwrap_err();
        let said = refused.to_string();
        assert!(
            said.contains(&format!("node `{id}` doesn't")),
            "{id}: {said}"
        );
    }
    let kept: Json = preview.read("live_node").await.unwrap();
    assert_eq!(kept, corner, "the crop is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn darks_on_the_simulator_which_images_in_its_own_light_are_refused_as_lit() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let client = server.client();
    let thing = client.thing(dark::ID).await.unwrap();
    // Its settings are its Thing's properties.
    thing.write("frames", 2).await.unwrap();
    let refused = thing.run::<Json>("run", json!({})).await.unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("light reaches the sensor"), "{said}");
    // And the camera is left as it was.
    let preview = client.thing("preview").await.unwrap();
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();
    let mean = part_of(&mut main, (1_600, 1_200), |mean| mean > 20.0).await;
    assert!(mean > 20.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flat_on_the_simulator_is_refused_with_its_specimen_in_the_view_and_taken_without() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let client = server.client();
    let thing = client.thing(flat::ID).await.unwrap();
    thing.write("frames", 2).await.unwrap();
    // The specimen moves with the slide between the places.
    let refused = thing.run::<Json>("run", json!({})).await.unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("moved with the slide"), "{said}");
    assert!(said.contains("take the specimen out of the view"), "{said}");
    // Taken off, the view is empty, and the flat waits for its dark.
    let simulation = client.thing("simulation").await.unwrap();
    simulation
        .run::<Json>("remove_sample", json!({}))
        .await
        .unwrap();
    let job: Json = thing.run("run", json!({})).await.unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    let output = &job["result"]["output"];
    assert_eq!(output["applies"], false, "{job}");
    let report = &output["report"];
    assert_eq!(report["levels"].as_array().map(Vec::len), Some(3), "{job}");
    let summary = job["result"]["summary"].as_str().unwrap();
    assert!(summary.contains("run `dark`"), "{summary}");
}
