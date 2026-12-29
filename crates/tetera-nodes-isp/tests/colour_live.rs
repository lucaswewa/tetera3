//! Through the test kit (P1.16): the workspace's own server, simulated, with its colour
//! conditions on, P3.08's crosstalk, and its colour chart on the slide, a dark seeded, as
//! the kit's simulated server has no light to switch off (P3.13's is named in a
//! configuration). `white_balance` on the glass beside the chart and `colour_matrix` on it,
//! run through their Things: the live view then shows each of the chart's patches true,
//! within ΔE00 3 of its reference; each denoising node runs in it as its node (P2.24),
//! after the ISP's steps, which the colour's nodes are no choice for; and each part taken
//! out of the set is off. Each preview judged is `grab_jpeg`'s, of a frame exposed after
//! the call: after the stage is still where it was moved, and after a run that set the
//! camera otherwise has set it back; through the temporal mean, once its window has passed
//! the frames in flight as the stage stopped. In real time, on the simulated camera's own
//! clock: every wait is for a condition, the kit's net only catching what would otherwise
//! hang.

use serde_json::{Value as Json, json};
use std::path::Path;
use std::sync::Arc;
use tetera_client::{Client, Thing};
use tetera_ext_api::core::ManualClock;
use tetera_ext_api::node::{Channels, Image, Mosaic, Sites, Value};
use tetera_ext_api::ui::{MemorySettings, OwnerId, SettingsStore};
use tetera_imaging::colour::colorimetry::delta_e00_srgb;
use tetera_nodes_isp::Now;
use tetera_nodes_isp::colour::{self, BALANCE_IMAGE_NODE, BALANCE_NODE, CHART, MATRIX_NODE};
use tetera_nodes_isp::denoise::{BILATERAL_NODE, TEMPORAL_NODE};
use tetera_sim_camera::SimCameraSettings;
use tetera_store::calibration::{MasterDark, Measurement};
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// What a seed fails with.
type SeedError = Box<dyn std::error::Error + Send + Sync>;

/// P3.08's colour sensor: each colour of the mosaic sees some of the others' light.
const CROSSTALK: [[f32; 3]; 3] = [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]];

/// Beside the chart, µm: bare glass.
const GLASS: (f64, f64) = (2_000.0, 0.0);

/// From one patch's middle to the next's, µm: the simulator's chart's.
const PITCH: f64 = 180.0;

/// The side of the square of the view's middle measured, pixels: 48 µm through the
/// simulator's 10×, well within a patch.
const MIDDLE: u32 = 200;

/// The simulated camera's settings, and its set, as its settings store and its calibration
/// folder keep them, before the server starts: its crosstalk on, and a dark of its offset,
/// 100 counts at every site, of the camera as it starts.
fn seeded(root: &DataRoot) -> Result<(), SeedError> {
    let camera = json!({"version": 1, "values": {"crosstalk": CROSSTALK}});
    root.write(
        Path::new("settings").join("device.sim-camera.json"),
        camera.to_string(),
    )?;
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
    let sites = Image::new(w, h, Channels::One, vec![100u16; (w * h) as usize])?;
    let pixels = Value::Raw(Mosaic::new(pattern, significant_bits, Sites::from(sites))?);
    let dark = MasterDark {
        exposure_ms: now.exposure_ms,
        gain: now.gain,
        pixels,
    };
    sets.record(&now.setup, Measurement::Darks(vec![(dark, json!({}))]), 10)?;
    let owner = OwnerId::new("calibration.sets")?;
    let stored = memory.load(&owner)?.ok_or("the index written")?;
    root.write(
        "settings/calibration.sets.json",
        serde_json::to_vec(&stored)?,
    )?;
    Ok(())
}

/// A JPEG's middle, `MIDDLE` pixels square: each channel's mean, linear, from 0 to 1.
fn middle(jpeg: &[u8]) -> [f64; 3] {
    let image = tetera_jpeg::decode(jpeg, 256 << 20).unwrap();
    let (w, h) = (image.width() as usize, image.height() as usize);
    let samples = image.samples();
    let (x0, y0) = (w / 2 - MIDDLE as usize / 2, h / 2 - MIDDLE as usize / 2);
    let mut sums = [0.0; 3];
    for y in y0..y0 + MIDDLE as usize {
        for x in x0..x0 + MIDDLE as usize {
            for (c, sum) in sums.iter_mut().enumerate() {
                *sum += f64::from(samples[(y * w + x) * 3 + c]);
            }
        }
    }
    let n = f64::from(MIDDLE * MIDDLE);
    sums.map(|s| linear(s / n / 255.0))
}

/// An sRGB value, from 0 to 1, made linear.
fn linear(v: f64) -> f64 {
    match v <= 0.040_45 {
        true => v / 12.92,
        false => ((v + 0.055) / 1.055).powf(2.4),
    }
}

/// The view's middle in the live view's next preview, which `grab_jpeg` gives of a frame
/// exposed after the call.
async fn grabbed(client: &Client, preview: &Thing) -> [f64; 3] {
    let grab = async {
        let blob: Json = preview.run("grab_jpeg", json!({})).await.unwrap();
        let href = blob["href"].as_str().expect("a Blob's href");
        let id = href.rsplit_once("blob/").expect("a Blob's own").1;
        client.get(&format!("blob/{id}")).await.unwrap()
    };
    let answer = wait::within("the live view's next preview", NET, grab);
    middle(answer.await.unwrap().bytes())
}

/// The stage at (`x`, `y`), µm, and still.
async fn go(stage: &Thing, (x, y): (f64, f64)) {
    let to = json!({"x": x, "y": y});
    stage.run::<Json>("move_absolute", to).await.unwrap();
}

/// A run of the workflow Thing `thing` with `settings`, which succeeded: its job's output.
async fn ran(thing: &Thing, settings: Json) -> Json {
    for (name, value) in settings.as_object().unwrap() {
        thing.write(name, value).await.unwrap();
    }
    let job: Json = thing.run("run", json!({})).await.unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"]["output"].clone()
}

/// Each patch of the chart, row by row, as the live view shows it: its colour, scaled so that
/// the chart's white is its reference's, and its ΔE00 from its reference; and the scale.
async fn patches(client: &Client, stage: &Thing, preview: &Thing) -> (Vec<([f64; 3], f64)>, f64) {
    let mut seen = Vec::new();
    for j in 0..4 {
        for i in 0..6 {
            go(
                stage,
                ((f64::from(i) - 2.5) * PITCH, (f64::from(j) - 1.5) * PITCH),
            )
            .await;
            seen.push(grabbed(client, preview).await);
        }
    }
    let white = seen[18].iter().sum::<f64>() / 3.0;
    let scale = 0.9 / white;
    let judged = (seen.iter().zip(CHART))
        .map(|(colour, reference)| {
            let colour = colour.map(|v| v * scale);
            (colour, delta_e00_srgb(colour, reference))
        })
        .collect();
    (judged, scale)
}

/// How far apart `c`'s colours are: the largest over the least, less 1.
fn spread(c: [f64; 3]) -> f64 {
    let most = c.iter().copied().fold(f64::MIN, f64::max);
    let least = c.iter().copied().fold(f64::MAX, f64::min);
    most / least - 1.0
}

#[tokio::test(flavor = "multi_thread")]
async fn after_white_balance_and_colour_matrix_the_live_view_shows_the_charts_patches_true() {
    let server = Server::builder()
        .named("colour")
        .simulated()
        .seed(seeded)
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = client.thing("simulation").await.unwrap();
    simulation
        .write("sample_type", "colour_chart")
        .await
        .unwrap();
    let stage = client.thing("stage").await.unwrap();
    let preview = client.thing("preview").await.unwrap();
    // A viewer keeps the live view's session running between grabs, so that the temporal
    // mean's window fills. It is never read, which holds up nothing (ADR-0023).
    let _watching = preview.mjpeg("mjpeg_stream").await.unwrap();

    // On the glass beside the chart: warm, and the crosstalk's, until balanced.
    go(&stage, GLASS).await;
    let warm = grabbed(&client, &preview).await;
    assert!(spread(warm) > 0.2, "{warm:?}");
    let balance = client.thing(colour::WHITE_BALANCE).await.unwrap();
    let taken = ran(&balance, json!({"frames": 4})).await;
    assert!(taken["gains"].is_array(), "{taken}");
    let grey = grabbed(&client, &preview).await;
    assert!(spread(grey) < 0.02, "balanced: {warm:?} to {grey:?}");

    // On the chart, its middle in the view: the matrix, and every patch true.
    go(&stage, (0.0, 0.0)).await;
    let matrix = client.thing(colour::COLOUR_MATRIX).await.unwrap();
    let taken = ran(&matrix, json!({"frames": 2})).await;
    let report = &taken["report"];
    assert_eq!(
        report["pixel_um"],
        Json::Null,
        "no objective known: {report}"
    );
    assert!(
        report["matrix_error"]["max"].as_f64().unwrap() < 3.0,
        "{report}"
    );
    let (seen, scale) = patches(&client, &stage, &preview).await;
    for (k, (colour, error)) in seen.iter().enumerate() {
        assert!(
            *error < 3.0,
            "patch {k}: {colour:?} for {:?}, {error:.2}",
            CHART[k]
        );
    }

    // Each denoising node runs in the live view, after the ISP's steps: the red patch still
    // true. The colour's nodes are no choice for it, as the preview's recipe has them.
    let nodes: Vec<Json> = preview.read("live_nodes").await.unwrap();
    for id in [BALANCE_NODE, BALANCE_IMAGE_NODE, MATRIX_NODE] {
        assert!(!nodes.iter().any(|n| n["node"] == id), "{id} in {nodes:?}");
        let chosen = json!({"node": id, "parameters": {}});
        let refused = preview
            .write("live_node", &chosen)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&format!("node `{id}` doesn't")),
            "{id}: {refused}"
        );
    }
    go(&stage, (-2.5 * PITCH, -1.5 * PITCH)).await;
    for chosen in [
        json!({"node": TEMPORAL_NODE, "parameters": {"window": 4}}),
        json!({"node": BILATERAL_NODE, "parameters": {"sigma_range": 0.05}}),
    ] {
        assert!(
            nodes.iter().any(|n| n["node"] == chosen["node"]),
            "{nodes:?}"
        );
        preview.write("live_node", &chosen).await.unwrap();
        // As many previews through it as its window, or one, then the one judged, each of a
        // frame exposed once the last was shown: so that the temporal mean's window holds
        // only frames exposed since the move. The frames in flight as the stage stopped go
        // into it, and on a loaded machine one from before the move among them (ADR-0046).
        let window = chosen["parameters"]["window"].as_u64().unwrap_or(1);
        for _ in 0..window {
            grabbed(&client, &preview).await;
        }
        let red = grabbed(&client, &preview).await.map(|v| v * scale);
        let kept: Json = preview.read("live_node").await.unwrap();
        assert_eq!(kept, chosen, "it runs, and isn't taken out");
        let error: Json = preview.read("live_node_error").await.unwrap();
        assert_eq!(error, Json::Null, "{error}");
        let error = delta_e00_srgb(red, CHART[0]);
        assert!(error < 3.0, "{chosen}: {red:?}, {error:.2}");
    }
    preview.reset("live_node").await.unwrap();

    // Each part taken out is off: without the matrix, the red patch shows the crosstalk.
    let out = ran(&matrix, json!({"take_out": true})).await;
    assert_eq!(out["matrix"], Json::Null, "{out}");
    let red = grabbed(&client, &preview).await.map(|v| v * scale);
    let error = delta_e00_srgb(red, CHART[0]);
    assert!(error > seen[0].1 + 3.0, "{red:?}, {error:.2}");
    // And without the white balance, the glass is warm again.
    go(&stage, GLASS).await;
    let out = ran(&balance, json!({"take_out": true})).await;
    assert_eq!(out["gains"], Json::Null, "{out}");
    let again = grabbed(&client, &preview).await;
    assert!(spread(again) > 0.2, "{again:?}");
}
