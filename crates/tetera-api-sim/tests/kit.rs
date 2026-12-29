//! Through the test kit (P1.16), the workspace's own server, simulated: loading a specimen
//! changes the image, and a fault shows in the status (P1.25's spec). In real time, on the
//! simulated devices' own clock: every wait is for a condition, the kit's net only catching
//! what would otherwise hang.

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client as HttpClient;
use hyper_util::rt::TokioExecutor;
use serde_json::{Value, json};
use std::path::Path;
use tetera_client::mjpeg::Frames;
use tetera_client::{Client, Thing};
use tetera_core::ErrorKind;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// Each channel's mean over a JPEG frame, from 0 to 255.
fn mean(jpeg: &[u8]) -> [f64; 3] {
    let decoded = tetera_jpeg::decode(jpeg, 1 << 26).unwrap();
    assert_eq!(decoded.colour(), tetera_jpeg::Colour::Rgb);
    let mut sums = [0.0; 3];
    for pixel in decoded.samples().as_chunks::<3>().0 {
        for (sum, sample) in sums.iter_mut().zip(pixel) {
            *sum += f64::from(*sample);
        }
    }
    let pixels = f64::from(decoded.width() * decoded.height());
    sums.map(|sum| sum / pixels)
}

/// How far apart two means are: the largest difference of a channel's.
fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f64::max)
}

/// The next frame `frames` gives whose mean `seen` takes: its mean.
async fn until_seen(frames: &mut Frames, what: &str, seen: impl Fn([f64; 3]) -> bool) -> [f64; 3] {
    let looking = async {
        loop {
            let frame = frames.next().await.unwrap().expect("the stream goes on");
            let m = mean(&frame);
            if seen(m) {
                return m;
            }
        }
    };
    wait::within(what, NET, looking).await.unwrap()
}

/// A JPEG of `w` × `h` pixels, all of `colour`.
fn jpeg(w: u32, h: u32, colour: [u8; 3]) -> Vec<u8> {
    let samples = colour.repeat((w * h) as usize);
    let pixels = tetera_jpeg::Pixels::rgb(&samples, w, h, 3 * w as usize).unwrap();
    let options = tetera_jpeg::Options::new(95, tetera_jpeg::Subsampling::S444).unwrap();
    tetera_jpeg::encode(pixels, options).unwrap()
}

/// What answered a request: its status, its media type, and its body.
struct Answered {
    status: u16,
    media_type: String,
    body: Bytes,
}

/// `PUT`s `body` to `url`, as `media_type`, as the app's upload would: the client speaks JSON,
/// so this is hyper's own.
async fn put(url: &str, media_type: &str, body: Vec<u8>) -> Answered {
    let request = hyper::Request::put(url)
        .header("content-type", media_type)
        .body(Full::new(Bytes::from(body)))
        .unwrap();
    let client = HttpClient::builder(TokioExecutor::new()).build_http();
    let answer = client.request(request).await.unwrap();
    let status = answer.status().as_u16();
    let media_type = (answer.headers().get("content-type"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    Answered {
        status,
        media_type,
        body,
    }
}

/// Where `simulation`'s description says a picture is uploaded: its link of `rel`
/// `edit-media`, on the client's origin.
async fn upload_url(client: &Client) -> String {
    let description = client.description("simulation").await.unwrap();
    let link = (description.links.iter())
        .find(|link| link.rel.as_deref() == Some("edit-media"))
        .expect("the upload's link");
    assert_eq!(link.media_type.as_deref(), Some("application/json"));
    assert!(
        link.href.ends_with("/simulation/sample_image"),
        "{}",
        link.href
    );
    client.url(&link.href)
}

/// The instrument's health, as `status` says it.
async fn level(status: &Thing) -> String {
    status.read("level").await.unwrap()
}

/// Waits until `status` says the instrument is `wanted`.
async fn until_level(status: &Thing, wanted: &str) {
    let what = format!("the instrument {wanted}");
    wait::until(&what, NET, || async {
        (level(status).await == wanted).then_some(())
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn loading_a_specimen_changes_the_image() {
    let server = Server::builder()
        .named("specimens")
        .simulated()
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = client.thing("simulation").await.unwrap();
    let preview = client.thing("preview").await.unwrap();
    let simulated: Value = simulation.read("simulated").await.unwrap();
    assert_eq!(simulated, json!({"stage": true, "camera": true}));
    assert_eq!(
        simulation.read::<String>("sample_type").await.unwrap(),
        "blobs"
    );
    assert!(simulation.read::<bool>("sample_loaded").await.unwrap());

    let mut frames = preview.mjpeg("lores_mjpeg_stream").await.unwrap();
    // The blobs, as the camera starts: a frame or two in, so the stream has settled.
    until_seen(&mut frames, "a first frame", |_| true).await;
    let blobs = until_seen(&mut frames, "a frame of the blobs", |_| true).await;

    // Tissue: stained, it darkens the field.
    simulation.write("sample_type", "tissue").await.unwrap();
    let tissue = until_seen(&mut frames, "a frame of the tissue", |m| {
        apart(m, blobs) > 20.0
    })
    .await;
    assert!(
        tissue.iter().sum::<f64>() < blobs.iter().sum::<f64>(),
        "{tissue:?} {blobs:?}"
    );

    // A picture before one is uploaded is refused, saying why, and the tissue stays.
    let e = simulation.write("sample_type", "image").await.unwrap_err();
    assert_eq!(e.status(), Some(422), "{e}");
    assert!(e.message().contains("upload"), "{e}");
    assert_eq!(
        simulation.read::<String>("sample_type").await.unwrap(),
        "tissue"
    );

    // A green picture, uploaded as the app would, where the description links: it lies on
    // the slide, repeated across it, and the frame is green.
    let url = upload_url(&client).await;
    let named = format!("{url}?name=green.jpg");
    let answered = put(&named, "image/jpeg", jpeg(64, 48, [40, 200, 60])).await;
    assert_eq!(
        answered.status,
        200,
        "{}",
        String::from_utf8_lossy(&answered.body)
    );
    assert!(answered.media_type.starts_with("application/json"));
    let laid: Value = serde_json::from_slice(&answered.body).unwrap();
    assert_eq!(
        laid,
        json!({"name": "green.jpg", "width": 64, "height": 48, "uploaded": true})
    );
    assert_eq!(
        simulation.read::<Value>("sample_image").await.unwrap(),
        laid
    );
    assert_eq!(
        simulation.read::<String>("sample_type").await.unwrap(),
        "image"
    );
    let green = until_seen(&mut frames, "a frame of the green picture", |[r, g, b]| {
        g > r + 50.0 && g > b + 50.0
    })
    .await;

    // What isn't a picture is refused as routes refuse, and the picture stays.
    let refused = put(&url, "image/png", b"not a picture".to_vec()).await;
    assert_eq!(refused.status, 422);
    assert_eq!(refused.media_type, "application/problem+json");
    let problem: Value = serde_json::from_slice(&refused.body).unwrap();
    assert!(
        problem["type"]
            .as_str()
            .unwrap()
            .ends_with("#invalid_argument"),
        "{problem}"
    );
    let unknown = put(
        &format!("{url}?label=x"),
        "image/jpeg",
        jpeg(4, 4, [0, 0, 0]),
    )
    .await;
    assert_eq!(
        unknown.status,
        422,
        "{}",
        String::from_utf8_lossy(&unknown.body)
    );
    assert_eq!(
        simulation.read::<Value>("sample_image").await.unwrap(),
        laid
    );

    // The slide off the stage: the light alone, brighter than anything on it.
    simulation
        .run::<Value>("remove_sample", json!({}))
        .await
        .unwrap();
    assert!(!simulation.read::<bool>("sample_loaded").await.unwrap());
    let light = until_seen(&mut frames, "a frame of the light alone", |m| {
        apart(m, green) > 40.0 && (0..3).all(|c| m[c] + 2.0 >= blobs[c])
    })
    .await;
    // Back on it, as it was.
    simulation
        .run::<Value>("load_sample", json!({}))
        .await
        .unwrap();
    until_seen(&mut frames, "the green picture again", |m| {
        apart(m, green) < 10.0
    })
    .await;
    assert!(apart(light, green) > 40.0);

    // A picture as large as a slide's photograph, past what axum takes by default, 2 MiB.
    let large = noise(1600, 1200);
    assert!(large.len() > 2 << 20, "{} bytes", large.len());
    let answered = put(&url, "image/jpeg", large).await;
    assert_eq!(
        answered.status,
        200,
        "{}",
        String::from_utf8_lossy(&answered.body)
    );
    let laid: Value = serde_json::from_slice(&answered.body).unwrap();
    assert_eq!(
        (laid["width"].as_u64(), laid["height"].as_u64()),
        (Some(1600), Some(1200))
    );
    assert_eq!(laid["name"], Value::Null);
}

/// A JPEG of `w` × `h` pixels of noise, which compresses little: many bytes.
fn noise(w: u32, h: u32) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let samples: Vec<u8> = (0..3 * w as usize * h as usize)
        .map(|_| {
            // xorshift64: noise enough, and the same each run.
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 56) as u8
        })
        .collect();
    let pixels = tetera_jpeg::Pixels::rgb(&samples, w, h, 3 * w as usize).unwrap();
    let options = tetera_jpeg::Options::new(100, tetera_jpeg::Subsampling::S444).unwrap();
    tetera_jpeg::encode(pixels, options).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_slides_settings_are_written_as_their_schemas_say() {
    let server = Server::builder()
        .named("settings")
        .simulated()
        .start_async()
        .await
        .unwrap();
    let simulation = server.client().thing("simulation").await.unwrap();
    // Each as it reads by default.
    assert_eq!(
        simulation.read::<f64>("blob_density").await.unwrap(),
        1500.0
    );
    let colour: String = simulation.read("colour").await.unwrap();
    assert_eq!(colour, "#965aaa; #d278a0; #6e78be; #be96c8");
    assert!(!simulation.read::<bool>("repeating").await.unwrap());
    assert_eq!(simulation.read::<f64>("tissue_nuclei").await.unwrap(), 1.0);
    assert_eq!(
        simulation.read::<Value>("sample_image").await.unwrap(),
        Value::Null
    );
    assert_eq!(
        simulation
            .read::<String>("sample_image_layout")
            .await
            .unwrap(),
        "repeat"
    );
    // Written, and read back as written.
    simulation.write("blob_density", 800.0).await.unwrap();
    simulation.write("colour", "#FF0000;#00ff00").await.unwrap();
    simulation.write("repeating", true).await.unwrap();
    simulation.write("tissue_eosin", 0.3).await.unwrap();
    simulation.write("noise_level", 0.5).await.unwrap();
    simulation.write("sample_image_scale", 2.0).await.unwrap();
    assert_eq!(simulation.read::<f64>("blob_density").await.unwrap(), 800.0);
    assert_eq!(
        simulation.read::<String>("colour").await.unwrap(),
        "#ff0000; #00ff00"
    );
    assert!(simulation.read::<bool>("repeating").await.unwrap());
    assert_eq!(simulation.read::<f64>("tissue_eosin").await.unwrap(), 0.3);
    assert_eq!(simulation.read::<f64>("noise_level").await.unwrap(), 0.5);
    assert_eq!(
        simulation.read::<f64>("sample_image_scale").await.unwrap(),
        2.0
    );
    // Refused, 422, by their schemas or by the simulator, and nothing changes.
    for (property, wrong) in [
        ("blob_density", json!(-1.0)),
        ("blob_density", json!(20_001.0)),
        ("colour", json!("red")),
        ("colour", json!("")),
        ("tissue_nuclei", json!(4.5)),
        ("noise_level", json!(11.0)),
        ("sample_type", json!("smear")),
        ("sample_image_scale", json!(0.0)),
        ("sample_image_layout", json!("tiled")),
    ] {
        let e = simulation.write(property, wrong.clone()).await.unwrap_err();
        assert_eq!(e.status(), Some(422), "{property} = {wrong}: {e}");
    }
    assert_eq!(simulation.read::<f64>("blob_density").await.unwrap(), 800.0);
    assert_eq!(
        simulation.read::<String>("colour").await.unwrap(),
        "#ff0000; #00ff00"
    );
    assert_eq!(
        simulation.read::<String>("sample_type").await.unwrap(),
        "blobs"
    );
    // Its panel, for the Settings tab, binds nothing it lacks.
    let panel: Value = simulation.read("settings_ui").await.unwrap();
    let text = panel.to_string();
    assert!(
        text.contains("sample_type") && text.contains("camera_disconnect"),
        "{text}"
    );
    assert!(!text.contains("broken"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fault_shows_in_the_status_and_clears_as_cleanly_as_it_came() {
    let server = Server::builder()
        .named("faults")
        .simulated()
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = client.thing("simulation").await.unwrap();
    let status = client.thing("status").await.unwrap();
    until_level(&status, "healthy").await;

    // The camera goes, and comes back, again and again: degraded while it is gone.
    for round in 0..3 {
        let faults: Value = (simulation.run("inject", json!({"fault": "camera_disconnect"})))
            .await
            .unwrap();
        assert_eq!(
            faults["camera"]["connected"], false,
            "round {round}: {faults}"
        );
        until_level(&status, "degraded").await;
        let said: Value = status.read("status").await.unwrap();
        let camera = (said["devices"].as_array().unwrap().iter())
            .find(|d| d["role"] == "camera")
            .unwrap();
        assert_eq!(camera["level"], "degraded", "{said}");
        let cleared: Value = simulation.run("clear", json!({})).await.unwrap();
        assert_eq!(cleared["camera"]["connected"], true, "{cleared}");
        until_level(&status, "healthy").await;
    }

    // A frame count dropped, and a fault named wrongly, as the action's schema refuses it.
    let dropped: Value = (simulation.run(
        "inject",
        json!({"fault": "camera_drop_frames", "frames": 3}),
    ))
    .await
    .unwrap();
    assert_eq!(dropped["camera"]["connected"], true);
    let e = (simulation.run::<Value>("inject", json!({"fault": "gremlins"})))
        .await
        .unwrap_err();
    assert_eq!(e.status(), Some(422), "{e}");
    let e = (simulation.run::<Value>("inject", json!({"fault": "camera_stall", "frames": 2})))
        .await
        .unwrap_err();
    assert_eq!(e.reason(), Some(ErrorKind::InvalidArgument), "{e}");

    // The stage hits a hard limit: in alarm, a fault, which clearing leaves, as it moves
    // nothing; homing ends it.
    let hit: Value = (simulation.run("inject", json!({"fault": "stage_hard_limit"})))
        .await
        .unwrap();
    assert_eq!(hit["stage"]["alarm"]["code"], 1, "{hit}");
    until_level(&status, "fault").await;
    let still: Value = simulation.run("clear", json!({})).await.unwrap();
    assert_eq!(still["stage"]["state"], "alarm", "{still}");
    assert_eq!(level(&status).await, "fault");
    let truth: Value = simulation.read("stage_truth").await.unwrap();
    assert_eq!(truth["state"], "alarm", "{truth}");
    let stage = client.thing("stage").await.unwrap();
    stage.run::<Value>("home", json!({})).await.unwrap();
    until_level(&status, "healthy").await;
    let faults: Value = simulation.read("faults").await.unwrap();
    assert_eq!(faults["stage"]["alarm"], Value::Null, "{faults}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_devices_settings_turn_the_conditions_on_and_the_truths_say_them() {
    // As Checkpoint C's configuration does (P3.08): through the simulated devices' own
    // settings, each owner's file in the data root's `settings`.
    let camera = json!({"version": 1, "values": {
        "mount_rotation_deg": 0.6,
        "magnification_factor": 0.988,
    }});
    // x runs the other way about its home, 0, and starts 1 mm from it: its carriage starts
    // 1 mm the other side.
    let stage = json!({"version": 1, "values": {
        "x_reversed": true,
        "start_x_um": 1000.0,
        "z_reversed": true,
        "y_end": true,
        "y_end_min_um": -2000.0,
        "y_end_max_um": 3000.0,
    }});
    let server = Server::builder()
        .named("conditions")
        .simulated()
        .seed(move |root| {
            let settings = Path::new("settings");
            root.write(settings.join("device.sim-camera.json"), camera.to_string())?;
            root.write(settings.join("device.sim-stage.json"), stage.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let simulation = server.client().thing("simulation").await.unwrap();
    let truths: Value = simulation.read("truths").await.unwrap();
    let camera = &truths["camera"];
    assert_eq!(camera["mount_rotation_deg"], 0.6, "{truths}");
    assert_eq!(camera["mount_flipped"], false);
    assert_eq!(camera["magnification_factor"], 0.988);
    let pixel = camera["pixel"].as_f64().unwrap();
    assert!((pixel - 0.24 / 0.988).abs() < 1e-9, "{pixel}");
    // Each other condition still off.
    assert_eq!(camera["focus_drift_um_min"], 0.0);
    assert_eq!(camera["optics_dust"], json!([]));
    let axes = truths["stage"].as_array().unwrap();
    let named: Vec<&str> = axes.iter().map(|a| a["axis"].as_str().unwrap()).collect();
    assert_eq!(named, ["x", "y", "z"]);
    assert_eq!(
        (&axes[0]["reversed"], &axes[2]["reversed"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(axes[1]["reversed"], false);
    assert_eq!(axes[1]["end"], json!({"min": -2000.0, "max": 3000.0}));
    assert_eq!(axes[0]["end"], Value::Null);
    assert_eq!(truths["target"], Value::Null, "the blobs");
    // Through the server, the camera is given the simulated stage itself, before the
    // assembly frames it: it images where the carriage truly is, not where the stage reads.
    let stage: Value = simulation.read("stage_truth").await.unwrap();
    assert_eq!(stage["reported"]["x"], 1000.0, "{stage}");
    assert_eq!(stage["position"]["x"], -1000.0, "{stage}");
    let camera: Value = simulation.read("camera_truth").await.unwrap();
    assert_eq!(camera["stage"]["x"], -1000.0, "{camera}");
    // The chart, chosen on the slide: its patches where the truths say.
    simulation
        .write("sample_type", "colour_chart")
        .await
        .unwrap();
    let truths: Value = simulation.read("truths").await.unwrap();
    assert_eq!(truths["target"]["kind"], "colour_chart");
    assert_eq!(truths["target"]["patches"].as_array().unwrap().len(), 24);
}
