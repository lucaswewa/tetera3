//! Through the test kit (P1.16): the workspace's own server, simulated, with P3.08's focus
//! drift turned on through the camera's own settings. A sequence of three points, autofocus
//! by its ID before each, keeps every frame in focus while the focus drifts by more than the
//! depth of field, and is a dataset in the Gallery, its card the sequence's, each frame at
//! its point (P4.06's spec; Checkpoint D's step 5, shorter). In real time, on the server's
//! own clock: every wait is for a run to end, the kit's net only catching what would
//! otherwise hang.

use serde_json::{Value as Json, json};
use std::path::Path;
use std::time::Duration;
use tetera_client::Thing;
use tetera_ext_api::core::UtcTime;
use tetera_testkit::{Server, wait};
use tetera_wf_sequence::{RECORD, SequenceRecord, preview_name};

/// The net a run takes beyond the sequence's own duration, failing rather than hanging: long,
/// as the server renders the simulator's frames on the CPU, a second or more each on a
/// machine that builds while it tests, and autofocus sweeps a step for each frame.
const RUN_NET: Duration = Duration::from_secs(900);

/// How fast the simulator's focus drifts, µm a minute: over two intervals of a minute, more
/// than the depth of field.
const DRIFT_UM_MIN: f64 = 6.0;

/// The shortest interval, s: a minute, so that the focus drifts by more than the depth of
/// field over the sequence's two.
const LEAST_INTERVAL_S: f64 = 60.0;

/// How many times one autofocus's time the interval is, at the least: a point's work
/// within its interval on a machine as busy as it was when that autofocus ran, and more.
const MARGIN: f64 = 3.0;

/// The depth of field of the simulator's 10× NA 0.28 on its 2.4 µm sites, µm:
/// `λ n / NA² + n e / (M NA)`.
fn depth_of_field() -> f64 {
    0.55 / (0.28 * 0.28) + 2.4 / (10.0 * 0.28)
}

/// A run of `thing`'s workflow, given `input`, within `net`: its job, which succeeded.
async fn ran(thing: &Thing, input: Json, net: Duration) -> Json {
    let job: Json = wait::within("a run", net, thing.run("run", input))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job
}

/// How long job `job` ran, s, by its start and its end.
fn took(job: &Json) -> f64 {
    let at = |key: &str| serde_json::from_value::<UtcTime>(job[key].clone()).unwrap();
    at("ended").nanos_since(at("started")) as f64 / 1e9
}

/// A number at `key` of `value`.
fn number(value: &Json, key: &str) -> f64 {
    (value[key].as_f64()).unwrap_or_else(|| panic!("no number `{key}` in {value}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sequence_autofocused_at_each_point_keeps_each_frame_in_focus_as_the_focus_drifts() {
    // As Checkpoint D's configuration does (P3.08): through the simulated camera's own
    // settings, its owner's file in the data root's `settings`.
    let camera = json!({"version": 1, "values": {"focus_drift_um_min": DRIFT_UM_MIN}});
    let server = Server::builder()
        .named("sequence")
        .simulated()
        .seed(move |root| {
            let settings = Path::new("settings");
            root.write(settings.join("device.sim-camera.json"), camera.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = client.thing("simulation").await.unwrap();
    let truths: Json = simulation.read("truths").await.unwrap();
    assert_eq!(
        truths["camera"]["focus_drift_um_min"], DRIFT_UM_MIN,
        "{truths}"
    );

    // Autofocus, by its ID, as the sequence runs it, on the defaults: its range the
    // sequence's, 120 µm, as `autofocus` keeps it, and the rest of its settings as kept.
    let autofocus = client.thing("autofocus").await.unwrap();
    let focused = ran(&autofocus, json!({}), RUN_NET).await;
    // The interval: a minute, or more on a machine where autofocus takes longer, so that
    // each point's work is within its interval, and none is skipped.
    let autofocus_s = took(&focused);
    let interval_s = LEAST_INTERVAL_S.max((MARGIN * autofocus_s).ceil());
    println!("autofocus took {autofocus_s:.1} s; the interval is {interval_s} s");

    let sequence = client.thing("sequence").await.unwrap();
    let settings = json!({"settings": {
        "interval_s": interval_s,
        "duration_s": 2.0 * interval_s,
        "autofocus": true,
        "name": "Drifting",
    }});
    let net = RUN_NET + Duration::from_secs_f64(2.0 * interval_s);
    let job = ran(&sequence, settings, net).await;
    let output = &job["result"]["output"];
    assert_eq!(
        (&output["frames"], &output["points"]),
        (&json!(3), &json!(3)),
        "{job}"
    );
    assert_eq!(output["skipped"], json!([]), "{job}");
    assert_eq!(output["autofocus_failed"], json!([]), "{job}");
    println!("the sequence took {:.1} s", took(&job));

    // The focus now, and when, by the server's clock: each frame's is the focus now, less
    // the drift since the frame was exposed.
    let truth: Json = simulation.read("camera_truth").await.unwrap();
    let in_focus_now = number(&truth, "in_focus_z");
    let stage: Json = simulation.read("stage_truth").await.unwrap();
    let now = stage["at"]["mono"].as_u64().unwrap();
    let focus_at = |mono: u64| {
        let minutes = now.saturating_sub(mono) as f64 / 60e9;
        in_focus_now - DRIFT_UM_MIN * minutes
    };

    // Each frame, at its point, in focus there, as the Gallery gives it.
    let gallery = client.thing("gallery").await.unwrap();
    let dataset = output["dataset"].clone();
    let frames: Json = (gallery.run("frames", json!({"dataset": dataset})))
        .await
        .unwrap();
    let frames = frames.as_array().unwrap();
    assert_eq!(frames.len(), 3, "{frames:?}");
    let dof = depth_of_field();
    let mut seen = Vec::new();
    for (k, view) in frames.iter().enumerate() {
        let frame = &view["frame"];
        let point = &frame["record"]["place"]["point"];
        assert_eq!(point["index"], k, "{frame}");
        // At or after its point's time, and before the next's: its autofocus took less.
        let elapsed_s = number(point, "elapsed") / 1e3;
        let due_s = interval_s * k as f64;
        assert!(
            (due_s..due_s + interval_s).contains(&elapsed_s),
            "point {k}'s frame {elapsed_s:.1} s from the start"
        );
        let exposed = frame["meta"]["exposure_start"]["mono"].as_u64().unwrap();
        let z = number(&frame["record"]["stage"], "z");
        let focus = focus_at(exposed);
        println!(
            "point {k}: {elapsed_s:.1} s from the start, z = {z:.2} µm, {:+.2} µm from the \
             focus then",
            z - focus
        );
        assert!(
            (z - focus).abs() <= dof / 2.0,
            "point {k}'s frame at z = {z:.2} µm, {:+.2} µm from the focus then",
            z - focus
        );
        assert!(view["preview"].is_string(), "point {k}'s preview: {view}");
        seen.push((z, focus));
    }
    // The focus drifted by more than the depth of field: the first frame's z, kept, would
    // have left the last out of focus.
    let (first_z, _) = seen[0];
    let (_, last_focus) = seen[2];
    println!(
        "the focus moved {:+.2} µm from the first frame's z, the depth of field {dof:.2} µm",
        last_focus - first_z
    );
    assert!(
        (last_focus - first_z).abs() > dof / 2.0,
        "the focus moved {:+.2} µm from the first frame's z",
        last_focus - first_z
    );

    // The dataset in the Gallery, as the sequence's card shows it.
    let listed: Json = gallery.run("list_data", json!({})).await.unwrap();
    let entries = listed["entries"].as_array().unwrap();
    let entry = (entries.iter())
        .find(|e| e["card"]["dataset"] == dataset)
        .unwrap_or_else(|| panic!("the sequence's dataset in {entries:?}"));
    let card = &entry["card"];
    assert_eq!(card["card_type"], "tetera.sequence", "{card}");
    assert_eq!(card["kind"], "sequence");
    assert_eq!(card["state"], "complete");
    assert_eq!(card["name"], "Drifting");
    assert_eq!(
        (&entry["frames"], &entry["planned"]),
        (&json!(3), &json!(3))
    );
    assert!(entry["links"]["thumbnail"].is_string(), "{entry}");
    let viewer = entry["links"]["viewer"].as_str().unwrap();
    assert!(viewer.contains("{index}"), "its frames' previews: {viewer}");

    // Its artifacts: each frame's preview, named by its point, and its record, fetched.
    let details: Json = gallery
        .run("details", json!({"dataset": dataset}))
        .await
        .unwrap();
    let artifacts = details["artifacts"].as_array().unwrap();
    let named = |name: &str| {
        (artifacts.iter())
            .find(|a| a["artifact"]["name"] == name)
            .unwrap_or_else(|| panic!("`{name}` in {artifacts:?}"))
    };
    for k in 0..3 {
        named(&preview_name(k));
    }
    let href = named(RECORD)["href"].as_str().unwrap().to_owned();
    let answer = client.get(&href).await.unwrap();
    assert_eq!(answer.status(), 200, "{href}");
    let record: SequenceRecord = serde_json::from_slice(answer.bytes()).unwrap();
    assert_eq!(record.points, 3);
    assert_eq!(record.skipped, Vec::<u64>::new());
    for (k, taken) in record.taken.iter().enumerate() {
        assert_eq!((taken.point, taken.frame), (k as u64, Some(k as u64)));
        let z = taken
            .focus_um
            .expect("each point's autofocus found a focus");
        let (frame_z, _) = seen[k];
        assert!((z - frame_z).abs() <= 0.32, "point {k}: {z} and {frame_z}");
    }
}
