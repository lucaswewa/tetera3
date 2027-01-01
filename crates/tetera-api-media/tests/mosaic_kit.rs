//! Through the test kit (P1.16): the workspace's own server serves the live mosaics' routes
//! on an instrument with no camera and on the simulated one, as `things` serves them (P4.00).
//! A scan its data root held when it started, finished, has no live mosaic, and says why; nor
//! has what isn't a scan, or a dataset.
//!
//! And on the server m4.md's table calls calibrated, with tissue in view: the simulated
//! instrument with its light (P3.13), its settings seeded with the camera–stage mapping's and
//! the background's records, and the `simulation` Thing's slide its tissue. P4.02's snake, run
//! as the app runs it, writes its scan a frame at a time, and the scan's mosaic grows at the
//! route as it does, each frame where its stage position puts it: on the simulator's
//! defaults, and with its camera turned on its mount. In real time, on the server's own
//! clock: every wait is for a drawing or for the run to end, the kit's net only catching what
//! would otherwise hang.

mod common;

use common::jpeg_size;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_api_media::mosaic::{FRAMES, LONGEST, Outline};
use tetera_client::Client;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::{
    Affine2, Clock, FrameLayout, FramePool, Id, PixelFormat, PointUm, StagePos, SystemClock, Um,
};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetSpec, FrameRecord, FrameShape, Place};
use tetera_testkit::{DataRoot, Server, wait};

/// What a seed may fail with, as the kit's builder takes it.
type SeedError = Box<dyn std::error::Error + Send + Sync>;

/// The simulated camera's pixel on the slide on its defaults, µm: its sensor's 2.4 µm sites
/// through its own 10× objective. The `simulation` Thing's truth is checked against it.
const PIXEL: f64 = 0.24;

/// How near its target the simulated stage ends a move, µm: its step.
const STEP_UM: f64 = 0.3125;

/// The snake's sites on P4.01's defaults: 3 columns by 2 rows.
const SITES: u64 = 6;

/// How far apart the snake's fields are in the image on P4.01's defaults, pixels across and
/// down: (1 − 0.35) of the simulated camera's 1,600 × 1,200 frame.
const FIELDS_APART: (f64, f64) = (1_040.0, 780.0);

/// The net a scan's waits take, failing rather than hanging: long, as the server renders the
/// simulator's frames on the CPU, a second or more each on a machine that builds while it
/// tests (P4.02's kit test).
const RUN_NET: Duration = Duration::from_secs(900);

/// The background's record as the server wrote it for the simulated camera, and as its
/// settings store keeps it: P3.12's, which the Calibrations tab's end-to-end tests seed.
const BACKGROUND: &str =
    include_str!("../../../web/e2e/features/calibrations/records/background.json");

/// A scan of one frame, written and finished in `root`'s store before the server starts, and a
/// capture begun there: their IDs.
fn seeded(root: &DataRoot) -> tetera_ext_api::core::Result<(Id<Dataset>, Id<Dataset>)> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let store = tetera_store::open(&root.datasets(), clock)?;
    let project = store.ensure_project("Seeded")?;
    let shape = FrameShape::new(PixelFormat::Rgb8, 64, 48)?;
    let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
    spec.camera_to_stage = Some(Affine2::new(-0.25, 0.0, 0.0, 0.0, -0.25, 0.0));
    let mut scan = store.begin(project.id, spec)?;
    let layout = FrameLayout::new(PixelFormat::Rgb8, 64, 48)?;
    let pool = FramePool::new(layout, 1, &HostAllocator)?;
    let mut frame = pool
        .take()
        .map_err(|e| tetera_ext_api::core::Error::internal(e.to_string()))?;
    frame.data_mut().fill(120);
    let record = FrameRecord {
        stage: Some(StagePos::new(Um(100.0), Um(100.0), Um(0.0))),
        place: Place {
            site: Some(Site {
                index: 0,
                column: None,
                row: None,
            }),
            ..Place::default()
        },
        ..FrameRecord::default()
    };
    scan.write(&frame.freeze(), record)?;
    let scan = scan.finish()?.id;
    let capture = store.begin(project.id, DatasetSpec::new("snap", DatasetKind::Capture))?;
    Ok((scan, capture.id()))
}

/// `reference` refused as not found: what it said.
async fn not_found(client: &Client, reference: &str) -> String {
    let refused = client.get(reference).await.unwrap_err();
    assert_eq!(refused.status(), Some(404), "{reference}: {refused}");
    refused.message().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_routes_are_served_with_no_camera_or_the_simulated_one_and_say_what_has_no_mosaic() {
    for simulated in [false, true] {
        let ids = Arc::new(Mutex::new(None));
        let into = ids.clone();
        let name = if simulated {
            "mosaics-simulated"
        } else {
            "mosaics-bare"
        };
        let builder = Server::builder().named(name).seed(move |root| {
            *into.lock().unwrap() = Some(seeded(root)?);
            Ok(())
        });
        let builder = if simulated {
            builder.simulated()
        } else {
            builder
        };
        let server = builder.start_async().await.unwrap();
        let client = server.client();
        let things = client.things().await.unwrap();
        assert_eq!(things.contains_key("preview"), simulated, "{things:?}");
        let (scan, capture) = ids.lock().unwrap().expect("the seed ran");
        // Finished before the server started: never followed, so not among the last kept.
        let said = not_found(&client, &format!("mosaics/{scan}")).await;
        assert!(
            said.contains("has finished, and isn't among the last 4"),
            "{said}"
        );
        // The capture was being written when its store closed: incomplete now, and no scan.
        let said = not_found(&client, &format!("mosaics/{capture}/tiles")).await;
        assert!(said.contains("is a capture, not a scan"), "{said}");
        let nowhere: Id<Dataset> = Id::new();
        let said = not_found(&client, &format!("mosaics/{nowhere}")).await;
        assert!(said.contains(&nowhere.to_string()), "{said}");
        let said = not_found(&client, "mosaics/not-an-id").await;
        assert!(said.contains("there's no dataset `not-an-id`"), "{said}");
    }
}

/// The camera's matrix as the simulator has it (P3.08), by rows: the stage's move, µm, that
/// moves the image's content a pixel right, its first column, and a pixel down, its second.
/// [`PIXEL`] µm a pixel, the camera turned `degrees` on its mount after its mirror, if
/// `flipped`, over a stage none of whose axes runs the other way.
fn image_to_stage(degrees: f64, flipped: bool) -> [[f64; 2]; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let f = if flipped { -1.0 } else { 1.0 };
    let mount = [[cos * f, -sin], [sin * f, cos]];
    mount.map(|row| row.map(|v| -PIXEL * v))
}

/// Fills `root` as m4.md's table has the server calibrated, with tissue in view: the
/// camera–stage mapping's record, the simulator's truth for its camera turned `degrees` on
/// its mount after its mirror, if `flipped`, as P4.02's kit test keeps it; and the
/// background's, [`BACKGROUND`]. Each is kept as the server's settings store keeps it, as the
/// kit's seeding binary keeps settings. The camera is turned, if it is, by its own settings,
/// as P3.08's conditions turn it.
fn calibrated(root: &DataRoot, degrees: f64, flipped: bool) -> Result<(), SeedError> {
    let settings = Path::new("settings");
    if degrees != 0.0 || flipped {
        let turned = json!({"mount_rotation_deg": degrees, "mount_flipped": flipped});
        let kept = json!({"version": 1, "values": turned});
        root.write(settings.join("device.sim-camera.json"), kept.to_string())?;
    }
    let record = json!({
        // The simulated camera as the server sets it up: a mapping is for one setup.
        "setup": {
            "camera": "Tetera simulated camera",
            "serial": null,
            "mode": 0,
            "format": {"kind": "bayer16", "pattern": "RGGB", "significant_bits": 12},
            "binning": {"x": 1, "y": 1},
            "roi": null,
            "width": 1_600,
            "height": 1_200,
            "objective": null,
        },
        "made": "1970-01-01T00:00:00Z",
        "image_to_stage": image_to_stage(degrees, flipped),
        "step_um": STEP_UM,
        // As `Geometry::of` has it for a camera turned on its mount: its pixel, its turn and
        // its mirror, square.
        "geometry": {
            "pixel_um": PIXEL,
            "rotation_deg": degrees,
            "mirrored": flipped,
            "anisotropy": 0.0,
            "skew_deg": 0.0,
        },
        "residual": 0.0,
        "axes": [],
        "moves": [],
    });
    let kept = json!({"version": 1, "values": record});
    let mapping = settings.join("calibration.camera_stage_mapping.json");
    root.write(mapping, kept.to_string())?;
    root.write(settings.join("calibration.background.json"), BACKGROUND)?;
    Ok(())
}

/// Scan `id`'s drawing once it holds more than `after` frames, or the scan has finished: its
/// outline and its JPEG, fetched one after the other, and holding the same frames.
async fn newer(client: &Client, id: &str, after: u64) -> (Outline, Vec<u8>) {
    let what = format!("scan {id}'s mosaic of more than {after} frames");
    wait::until(&what, RUN_NET, || async {
        let jpeg = match client.get(&format!("mosaics/{id}")).await {
            Ok(jpeg) => jpeg,
            // Before its first frame is drawn.
            Err(e) if e.status() == Some(404) => return None,
            Err(e) => panic!("{e}"),
        };
        let frames: u64 = jpeg.header(FRAMES)?.parse().unwrap();
        let tiles = format!("mosaics/{id}/tiles");
        let outline: Outline = client.get_json(&tiles).await.unwrap();
        let newer = outline.frames > after || outline.finished;
        (newer && outline.frames == frames).then(|| (outline, jpeg.bytes().to_vec()))
    })
    .await
    .unwrap()
}

/// What P4.02's snake drew, run on a server calibrated, with tissue in view.
struct Snaked {
    /// The server, still running.
    server: Server,
    /// The scan's dataset.
    id: String,
    /// Each drawing of its mosaic as the scan was written, fetched in turn, each holding more
    /// frames than the last; the last once it had finished.
    drawings: Vec<(Outline, Vec<u8>)>,
    /// The camera's matrix, as the simulator has it and the mapping kept.
    image_to_stage: [[f64; 2]; 2],
}

/// P4.02's snake on P4.01's defaults, 3 × 2 fields overlapping by 0.35, a capture at each
/// site, run as the app runs it on a server named `name`, calibrated, with tissue in view,
/// its camera turned `degrees` on its mount after its mirror, if `flipped`; and its mosaic
/// fetched as it grows.
async fn snaked(name: &str, degrees: f64, flipped: bool) -> Snaked {
    let server = Server::builder()
        .named(name)
        .simulated()
        .illumination("sim-light")
        .seed(move |root| calibrated(root, degrees, flipped))
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    // The mapping kept is the simulator's truth; and its tissue is in view.
    let m = image_to_stage(degrees, flipped);
    let simulation = client.thing("simulation").await.unwrap();
    let truths: Value = simulation.read("truths").await.unwrap();
    let truth: [[f64; 2]; 2] = serde_json::from_value(truths["image_to_stage"].clone()).unwrap();
    let pairs = truth.iter().flatten().zip(m.iter().flatten());
    let same = pairs.into_iter().all(|(t, k)| (t - k).abs() < 1e-9);
    assert!(same, "the simulator's {truth:?}, the mapping's {m:?}");
    simulation.write("sample_type", "tissue").await.unwrap();

    let snake = client.thing("snake_workflow").await.unwrap();
    let settings = json!({"at_each_site": "capture", "stitch_automatically": false});
    let mut run = (snake.invoke("run", json!({"settings": settings})).await).unwrap();
    let gallery = client.thing("gallery").await.unwrap();
    let id = wait::until("the scan begun", RUN_NET, || async {
        let listed: Value = gallery.run("list_data", json!({})).await.unwrap();
        let entries = listed["entries"].as_array()?;
        let scan = entries.iter().find(|e| e["card"]["kind"] == "scan")?;
        scan["card"]["dataset"].as_str().map(str::to_owned)
    })
    .await
    .unwrap();

    // Its mosaic as the scan goes: each drawing newer than the last, until it has finished.
    let mut drawings: Vec<(Outline, Vec<u8>)> = Vec::new();
    while !drawings.last().is_some_and(|(o, _)| o.finished) {
        let after = drawings.last().map_or(0, |(o, _)| o.frames);
        drawings.push(newer(&client, &id, after).await);
    }
    let job = wait::within("the snake's run", RUN_NET, run.output::<Value>()).await;
    let job = job.unwrap().unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    let output = &job["result"]["output"];
    assert_eq!(output["dataset"], id.as_str(), "{output}");
    assert_eq!(output["images"], SITES, "{output}");
    Snaked {
        server,
        id,
        drawings,
        image_to_stage: m,
    }
}

/// That `snaked`'s mosaic grew as its scan was written, a drawing holding fewer frames than
/// the scan before it had finished. That each drawing holds the scan's first frames, each
/// where its stage position puts it back through the camera's matrix, at −M⁻¹ · s, inside the
/// drawing, within [`LONGEST`] on its longer side, and its JPEG the size the outline says.
/// That the last holds the whole scan, each tile where the snake's plan put its field, to
/// within the stage's step. And that the server said how its tiles are developed, and no
/// trouble.
fn assert_grew_each_frame_where_its_stage_puts_it(snaked: &Snaked) {
    let Snaked {
        server,
        id,
        drawings,
        image_to_stage: m,
    } = snaked;
    let unfinished: Vec<u64> = (drawings.iter())
        .filter(|(o, _)| !o.finished)
        .map(|(o, _)| o.frames)
        .collect();
    assert!(
        unfinished.first().is_some_and(|&n| n < SITES),
        "{unfinished:?}"
    );
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    // −M⁻¹ · s, worked out here rather than by the library.
    let back = |s: &PointUm| {
        (
            -(m[1][1] * s.x - m[0][1] * s.y) / det,
            -(-m[1][0] * s.x + m[0][0] * s.y) / det,
        )
    };
    for (outline, jpeg) in drawings {
        let frames: Vec<u64> = outline.tiles.iter().map(|t| t.frame).collect();
        assert_eq!(
            frames,
            (0..outline.frames).collect::<Vec<_>>(),
            "{outline:?}"
        );
        assert!(outline.passed.is_empty(), "{outline:?}");
        assert!(outline.width.max(outline.height) <= LONGEST, "{outline:?}");
        assert_eq!(jpeg_size(jpeg), (outline.width, outline.height));
        let expected: Vec<(f64, f64)> = outline.tiles.iter().map(|t| back(&t.stage)).collect();
        let least = (
            expected.iter().map(|p| p.0).fold(f64::INFINITY, f64::min),
            expected.iter().map(|p| p.1).fold(f64::INFINITY, f64::min),
        );
        for (tile, want) in outline.tiles.iter().zip(&expected) {
            let x = (want.0 - least.0) * outline.scale;
            let y = (want.1 - least.1) * outline.scale;
            assert!(
                (tile.x - x).abs() < 1e-6 && (tile.y - y).abs() < 1e-6,
                "frame {}: drawn at ({}, {}), not ({x}, {y})",
                tile.frame,
                tile.x,
                tile.y
            );
            // Inside the drawing, its size floored to whole pixels (microscope's).
            let (w, h) = (f64::from(tile.width), f64::from(tile.height));
            let inside = tile.x >= 0.0 && tile.y >= 0.0;
            let inside = inside && tile.x + w < f64::from(outline.width) + 1.0;
            let inside = inside && tile.y + h < f64::from(outline.height) + 1.0;
            assert!(inside, "frame {}: {outline:?}", tile.frame);
        }
    }
    let last = &drawings.last().unwrap().0;
    assert!(last.finished, "{last:?}");
    assert_eq!((last.frames, last.tiles.len() as u64), (SITES, SITES));
    assert_eq!(last.calibration, None, "no set taken: {last:?}");
    // Each where the snake's plan put its field: right and down in the image, however the
    // camera is turned, to within the stage's step at each end.
    let first = (last.tiles.iter())
        .find(|t| (t.site.column, t.site.row) == (Some(0), Some(0)))
        .unwrap();
    let most = 2.0 * STEP_UM * std::f64::consts::SQRT_2 / PIXEL;
    for tile in &last.tiles {
        let (column, row) = (tile.site.column.unwrap(), tile.site.row.unwrap());
        let across = (tile.x - first.x) / last.scale - FIELDS_APART.0 * f64::from(column);
        let down = (tile.y - first.y) / last.scale - FIELDS_APART.1 * f64::from(row);
        assert!(
            across.hypot(down) <= most,
            "frame {} at ({column}, {row}): off by ({across:.2}, {down:.2}) pixels",
            tile.frame
        );
    }
    // Said, as the server logs it: how its tiles are developed, of this scan, and no trouble.
    let said = server.said();
    let how = (said.lines())
        .find(|line| line.contains("The scan names no calibration set"))
        .unwrap_or_else(|| panic!("nothing said of how its tiles are developed:\n{said}"));
    assert!(how.contains(&format!("dataset={id}")), "{how}");
    let trouble: Vec<&str> = (said.lines())
        .filter(|line| line.contains("WARN") && line.contains(" tetera_api_media::mosaic: "))
        .collect();
    assert!(trouble.is_empty(), "{trouble:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_servers_snake_grows_its_mosaic_at_the_route_each_frame_where_its_stage_puts_it() {
    // The simulator's defaults: the camera upright on its mount.
    let snaked = snaked("mosaics-snake", 0.0, false).await;
    assert_grew_each_frame_where_its_stage_puts_it(&snaked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_camera_turned_the_snakes_mosaic_puts_each_frame_where_its_stage_puts_it() {
    // A twelfth of a turn, unmirrored: a matrix unlike its transpose, whose inverse is no
    // multiple of the stage's position.
    let snaked = snaked("mosaics-snake-turned", 30.0, false).await;
    assert_grew_each_frame_where_its_stage_puts_it(&snaked);
}
