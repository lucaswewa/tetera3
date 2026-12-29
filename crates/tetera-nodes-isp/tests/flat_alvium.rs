//! A flat and its darks on a real Allied Vision camera through the test kit, as Checkpoint
//! C's step 6 takes them (`configs/allied-vision-alvium.toml`: the simulated stage, no
//! light the instrument drives), with `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it;
//! without the variable, the test says it was skipped and passes.
//!
//! A person at the camera does what the test says on its standard error: lights it evenly,
//! with no specimen in the view, for the flat; covers it for the darks, which the test sees
//! the preview go dark for; and uncovers it, for the test to judge the corrected preview.
//! Its nets are long enough for a person, and each wait is for what the preview shows.

use serde_json::{Value as Json, json};
use std::path::Path;
use std::time::Duration;
use tetera_client::Client;
use tetera_client::mjpeg::Frames;
use tetera_nodes_isp::{dark, flat};
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// The variable naming the camera.
const CAMERA: &str = "TETERA_VIMBA_CAMERA";

/// How long the test waits for the person at the camera, at most.
const PERSON: Duration = Duration::from_secs(600);

/// How long a run of `flat` or `dark` may take, at most: a real camera's frames, 16 at each
/// place, at exposures up to the camera's longest the darks may need.
const RUN: Duration = Duration::from_secs(600);

/// The cells the preview's evenness is judged over, pixels each way.
const CELL: usize = 32;

/// The camera's status, as the server says it.
async fn status(client: &Client) -> Json {
    let thing = client.thing("status").await.unwrap();
    thing.read("status").await.unwrap()
}

/// A part of the preview's stream, decoded to grey: its size, and its samples.
async fn frame(frames: &mut Frames) -> ((usize, usize), Vec<f64>) {
    let part = frames.next().await.unwrap().expect("the stream is open");
    let image = tetera_jpeg::decode(&part, 256 << 20).unwrap();
    let (w, h) = (image.width() as usize, image.height() as usize);
    let channels = image.samples().len() / (w * h);
    let grey = (image.samples().chunks(channels))
        .map(|px| px.iter().map(|v| f64::from(*v)).sum::<f64>() / channels as f64)
        .collect();
    ((w, h), grey)
}

/// The mean of `values`.
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

/// How uneven a preview is: its worst cell's mean against the frame's, a share.
fn unevenness(((w, h), grey): &((usize, usize), Vec<f64>)) -> f64 {
    let whole = mean(grey);
    let mut worst = 0.0f64;
    for cy in 0..h / CELL {
        for cx in 0..w / CELL {
            let mut sum = 0.0;
            for y in cy * CELL..(cy + 1) * CELL {
                sum += grey[y * w + cx * CELL..y * w + (cx + 1) * CELL]
                    .iter()
                    .sum::<f64>();
            }
            let cell = sum / (CELL * CELL) as f64;
            worst = worst.max((cell / whole - 1.0).abs());
        }
    }
    worst
}

/// Waits for a preview whose mean `fits`, telling the person `told` first.
async fn shown(
    frames: &mut Frames,
    told: &str,
    fits: impl Fn(f64) -> bool,
) -> ((usize, usize), Vec<f64>) {
    eprintln!("{told}");
    let found = wait::within(told, PERSON, async {
        loop {
            let frame = frame(frames).await;
            if fits(mean(&frame.1)) {
                return frame;
            }
        }
    });
    found.await.unwrap_or_else(|e| panic!("{e}"))
}

/// A run of the workflow `id` through its Thing, which succeeded: its job's output.
async fn ran(client: &Client, id: &str) -> Json {
    let thing = client.thing(id).await.unwrap();
    let job = wait::within(id, RUN, thing.run::<Json>("run", json!({})));
    let job = job.await.unwrap().unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"]["output"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flat_then_its_darks_with_the_camera_covered_even_the_alviums_preview() {
    let named = std::env::var(CAMERA).ok();
    let Some(id) = named.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) else {
        eprintln!("skipped: set {CAMERA} to Vimba X's ID for an Allied Vision camera to run it");
        return;
    };
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("configs")
        .join("allied-vision-alvium.toml");
    let text = std::fs::read_to_string(&file).expect("Checkpoint C's configuration");
    let config: toml::Table = toml::from_str(&text).expect("it parses");
    let devices = config["devices"].as_table().expect("its devices");
    assert_eq!(devices["camera"].as_str(), Some(tetera_vimba::KIND));
    assert!(devices.get("illumination").is_none(), "no light to switch");
    let stage = devices["stage"].as_str().expect("a stage").to_owned();
    let settings = json!({
        "version": tetera_vimba::VERSION,
        "values": { "serial": id, "transport_layers": "" },
    });
    let server = Server::builder()
        .named("isp-alvium")
        .stage(&stage)
        .camera(tetera_vimba::KIND)
        .seed(move |root| {
            let path = Path::new("settings").join("device.vimba.json");
            root.write(path, settings.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    wait::until("the camera is made", NET, || async {
        let status = status(&client).await;
        let devices = status["devices"].as_array()?.clone();
        let camera = devices.into_iter().find(|d| d["role"] == "camera")?;
        (camera["level"] == "healthy").then_some(camera)
    })
    .await
    .unwrap_or_else(|e| panic!("{e}: {}", server.said()));
    let preview = client.thing("preview").await.unwrap();
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();

    // The flat, in an even light: it waits for its dark.
    let lit = shown(
        &mut main,
        "Light the camera evenly, with no specimen in the view: the flat is taken next",
        |m| m > 40.0,
    )
    .await;
    let before = unevenness(&lit);
    let taken = ran(&client, flat::ID).await;
    eprintln!("the flat: {taken}");
    let applies = taken["applies"].as_bool().unwrap();
    let exposure = taken["report"]["exposure_ms"].clone();

    // Its darks, with the camera covered: the flat applies.
    let lit_mean = mean(&lit.1);
    shown(
        &mut main,
        "Cover the camera, so that no light reaches it: its darks are taken next",
        |m| m < 0.05 * lit_mean,
    )
    .await;
    let darks = ran(&client, dark::ID).await;
    eprintln!("the darks: {darks}");
    assert!(darks["flat_applies"].as_bool().unwrap(), "{darks}");
    let of = darks["darks"].as_array().unwrap();
    assert!(
        applies || of.iter().any(|d| d["exposure_ms"] == exposure),
        "{darks}"
    );

    // Uncovered, the preview, less its dark and divided by its flat, is even.
    let after = shown(
        &mut main,
        "Uncover the camera, in the light the flat was taken in",
        |m| m > 0.8 * lit_mean,
    )
    .await;
    let after = unevenness(&after);
    eprintln!("the preview's unevenness: {before:.4} before, {after:.4} after");
    assert!(after < 0.03, "{before} evened to {after}");
}
