//! The workflow `stitch` (P4.04) through the test kit (P1.16): the workspace's own server on
//! the simulator, with its light (P3.13), P3.08's fixed pattern on the camera and play in the
//! stage's axes, and the tissue on its slide, as m4.md's server "With a calibration set" is.
//!
//! 1. **The set,** taken through the server by `flat` and `dark`, as P3.13's kit test takes
//!    one: the flat on the empty slide in the light, then the darks with it off, the flat's
//!    exposure among them.
//! 2. **The scan,** 3 × 2 sites in a snake, 35 % apart, each visited through the `stage` Thing
//!    and taken through `capture`; then, the server stopped, written into its store as P4.02's
//!    scan writes one: each frame at its site, where the stage read, the scan naming the set
//!    (ADR-0039) and its camera–stage mapping, the `simulation` Thing's truth. The stage's
//!    play leaves each frame up to 4 µm from where the stage read, as the truths say.
//! 3. **The stitch,** the server started again: `stitch`, run through its Thing on the scan,
//!    writes a stitched image, which the Gallery lists with its card. Its viewer's link is the
//!    pyramid's descriptor, and beside it is each tile of every level, fetched by its name,
//!    as a deep-zoom viewer reckons and fetches them; each tile, as the table of tiles says,
//!    within a pixel of where the truths put it. The card's action, **Stitch again**, on the
//!    stitched image stitches the scan again; the scan deleted, both go with it.
//!
//! In real time, on the server's clock: every wait is for a condition, each net only catching
//! what would otherwise hang.

use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tetera_client::{Client, Thing};
use tetera_ext_api::core::frame::{FrameLayout, FramePool, HostAllocator};
use tetera_ext_api::core::{Affine2, Clock, Id, PointPx, SystemClock, Um};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetSpec, Place};
use tetera_testkit::wait;
use tetera_testkit::{DataRoot, Server};

/// The camera's settings: P3.08's fixed pattern on, as P3.13's kit test turns it on, for the
/// darks to take out; the vignetting is the camera's own, for the flat to.
const CAMERA: &str = r#"{"version": 1, "values": {
    "fixed_offset_e": 3.0,
    "fixed_response": 0.01,
    "hot_fraction": 2e-4
}}"#;

/// The stage's settings: each axis's play, Checkpoint C's, so that a frame lies up to 4 µm
/// from where the stage read, as the snake turns back, and only the stitch finds where.
const STAGE: &str = r#"{"version": 1, "values": {"x_play_um": 4.0, "y_play_um": 2.0}}"#;

/// How long a workflow's run may take before the test fails rather than hangs: long, as
/// P3.13's kit test's net is, for a machine that builds while it tests. Never a measure.
const RUN_NET: Duration = Duration::from_secs(600);

/// How long a read or a fetch may take before the test fails rather than hangs.
const NET: Duration = wait::NET;

/// The scan's grid: columns, rows, and how much neighbours overlap, P4.01's defaults.
const GRID: (u32, u32, f64) = (3, 2, 0.35);

/// The stitched image's card type, as `stitch` registers it.
const CARD: &str = "tetera.stitched";

/// A site of the scan, visited and taken.
struct Visit {
    /// The capture of its frame.
    capture: Id<Dataset>,
    /// Its place in the grid.
    column: u32,
    row: u32,
    /// Where the stage's carriage truly was, as the `simulation` Thing's truths say, µm.
    truly: (f64, f64),
}

/// A run of the workflow `thing` with `input`, once it has ended: its job, or why it was
/// refused.
async fn run(thing: &Thing, input: Value) -> tetera_client::Result<Value> {
    let running = thing.run::<Value>("run", input);
    (wait::within("a workflow's run", RUN_NET, running).await).expect("the run ended")
}

/// A run of the workflow `thing` with `input`, which succeeded: its job's result.
async fn ran(thing: &Thing, input: Value) -> Value {
    let job = run(thing, input).await.expect("the run");
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"].clone()
}

/// Switches `illumination`'s light on or off, at the level it has.
async fn switch(illumination: &Thing, on: bool) {
    let said: bool = (illumination.run("set_led", json!({"led_on": on})).await).unwrap();
    assert_eq!(said, on);
}

/// The set taken through the server, the flat first, then the darks: the set and its
/// version, as a scan names them.
async fn calibrated(client: &Client, simulation: &Thing) -> Value {
    let illumination = client.thing("illumination").await.unwrap();
    let (dark, flat) = (
        client.thing("dark").await.unwrap(),
        client.thing("flat").await.unwrap(),
    );
    simulation
        .run::<Value>("remove_sample", json!({}))
        .await
        .unwrap();
    let flat = ran(&flat, json!({})).await;
    assert_eq!(
        flat["output"]["applies"], false,
        "it waits for its dark: {flat}"
    );
    switch(&illumination, false).await;
    let darks = ran(&dark, json!({})).await;
    let output = &darks["output"];
    assert_eq!(output["flat_applies"], true, "{darks}");
    switch(&illumination, true).await;
    simulation
        .run::<Value>("load_sample", json!({}))
        .await
        .unwrap();
    json!({"set": output["set"], "version": output["version"]})
}

/// The stage's move for the image to move `d` pixels, through `m`, the truths' `image_to_stage`.
fn moved(m: [[f64; 2]; 2], d: (f64, f64)) -> (f64, f64) {
    (m[0][0] * d.0 + m[0][1] * d.1, m[1][0] * d.0 + m[1][1] * d.1)
}

/// The image's move, pixels, for the stage to move `s`, through `m`'s inverse.
fn unmoved(m: [[f64; 2]; 2], s: (f64, f64)) -> (f64, f64) {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    (
        (m[1][1] * s.0 - m[0][1] * s.1) / det,
        (-m[1][0] * s.0 + m[0][0] * s.1) / det,
    )
}

/// The grid's sites, in a snake, each visited through the `stage` Thing and taken through
/// `capture`, with where the stage's carriage truly was: the field moved a step along the
/// camera's own axes, back through the mapping, as P4.03's bench steps it; the stage at the
/// height that puts the tissue in focus, as the truths say, as a scan would focus it.
async fn scanned(client: &Client, simulation: &Thing, m: [[f64; 2]; 2]) -> Vec<Visit> {
    let stage = client.thing("stage").await.unwrap();
    let capture = client.thing("capture").await.unwrap();
    let truth: Value = simulation.read("camera_truth").await.unwrap();
    let view = &truth["view"];
    let (width, height) = (
        view["width"].as_f64().unwrap(),
        view["height"].as_f64().unwrap(),
    );
    let z = truth["in_focus_z"].as_f64().expect("where it is in focus");
    let (columns, rows, overlap) = GRID;
    let step = |n: u32, side: f64| (side * (1.0 - overlap)).round() * f64::from(n);
    let mut visits = Vec::new();
    for k in 0..columns * rows {
        let row = k / columns;
        let along = k % columns;
        let column = if row % 2 == 0 {
            along
        } else {
            columns - 1 - along
        };
        let (x, y) = moved(m, (-step(column, width), -step(row, height)));
        let to = json!({"x": x, "y": y, "z": z});
        stage.run::<Value>("move_absolute", &to).await.unwrap();
        let there: Value = simulation.read("camera_truth").await.unwrap();
        let focus = there["in_focus_z"].as_f64().unwrap() - there["stage"]["z"].as_f64().unwrap();
        assert!(
            focus.abs() < 1.0,
            "site {k} is {focus} µm out of focus: {there}"
        );
        let taken = ran(&capture, json!({"settings": {"name": format!("site {k}")}})).await;
        let id: Id<Dataset> = serde_json::from_value(taken["datasets"][0].clone()).unwrap();
        let truth: Value = simulation.read("stage_truth").await.unwrap();
        let (reported, position) = (&truth["reported"], &truth["position"]);
        let um = |v: &Value| v.as_f64().expect("µm");
        // The stage reads where it was sent, to a step; its carriage lies where its play left it.
        assert!((um(&reported["x"]) - x).abs() < 0.5, "{truth} for {to}");
        assert!((um(&reported["y"]) - y).abs() < 0.5, "{truth} for {to}");
        visits.push(Visit {
            capture: id,
            column,
            row,
            truly: (um(&position["x"]), um(&position["y"])),
        });
    }
    visits
}

/// The scan of `visits`, written into `root`'s store with the server stopped, as P4.02's scan
/// writes one: each capture's frame at its site, with its record, where the stage read; the
/// scan naming the calibration set `set`, and the camera–stage mapping `m`.
fn written(root: &DataRoot, visits: &[Visit], set: &Value, m: [[f64; 2]; 2]) -> Id<Dataset> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let store = tetera_store::open(&root.datasets(), clock).expect("the server's store");
    let first = store.read(visits[0].capture).expect("a capture");
    let shape = first.dataset().shape.expect("its frames' shape");
    let project = first.dataset().project;
    let camera_to_stage = Affine2::new(m[0][0], m[0][1], 0.0, m[1][0], m[1][1], 0.0);
    let mut spec = DatasetSpec::new("tissue", DatasetKind::Scan).with_shape(shape);
    spec.planned = Some(visits.len() as u64);
    spec.camera_to_stage = Some(camera_to_stage);
    spec.pixel_size = Some(Um(camera_to_stage.determinant().abs().sqrt()));
    spec.metadata = json!({"calibration": set});
    let mut writer = store.begin(project, spec).expect("a scan begun");
    let layout = FrameLayout::new(shape.format, shape.width, shape.height).expect("its layout");
    let pool = FramePool::new(layout, 1, &HostAllocator).expect("a pool");
    for (k, visit) in visits.iter().enumerate() {
        let capture = store.read(visit.capture).expect("a capture");
        let entry = capture.frames(0, 1).expect("its frame").remove(0);
        let packed = capture.pixels(0).expect("its pixels");
        let mut frame = pool.take().expect("a frame's buffer");
        let stride = frame.layout().stride;
        let row = packed.len() / shape.height as usize;
        for (y, bytes) in packed.chunks_exact(row).enumerate() {
            frame.data_mut()[y * stride..][..row].copy_from_slice(bytes);
        }
        *frame.meta_mut() = entry.meta.clone();
        let mut record = entry.record;
        record.place = Place {
            site: Some(Site {
                index: k as u32,
                column: Some(visit.column),
                row: Some(visit.row),
            }),
            ..Place::default()
        };
        writer
            .write(&frame.freeze(), record)
            .expect("a frame written");
    }
    writer.finish().expect("the scan finished").id
}

/// The number `name` says in `xml`, the descriptor.
fn attribute(xml: &str, name: &str) -> u32 {
    let key = format!("{name}=\"");
    let at = xml
        .find(&key)
        .unwrap_or_else(|| panic!("no {name} in {xml}"))
        + key.len();
    let value = xml[at..].split('"').next().expect("a value");
    value
        .parse()
        .unwrap_or_else(|e| panic!("{name}: {value}: {e}"))
}

/// A deep-zoom pyramid's geometry, as a viewer reckons it from the descriptor: its levels, from
/// one pixel up to the image, each the one above halved, rounding up; and each level cut into
/// tiles of `tile`, each with `overlap` more of its neighbours' on each side they have.
struct Reckoned {
    size: (u32, u32),
    tile: u32,
    overlap: u32,
}

impl Reckoned {
    fn top(&self) -> u32 {
        let longest = self.size.0.max(self.size.1);
        (0..)
            .find(|&n| 1u64 << n >= u64::from(longest))
            .expect("a level")
    }

    fn size_at(&self, level: u32) -> (u32, u32) {
        let scale = 1u64 << (self.top() - level);
        let side = |v: u32| u64::from(v).div_ceil(scale) as u32;
        (side(self.size.0), side(self.size.1))
    }

    fn tiles_at(&self, level: u32) -> (u32, u32) {
        let (w, h) = self.size_at(level);
        (w.div_ceil(self.tile), h.div_ceil(self.tile))
    }

    fn span(&self, n: u32, side: u32) -> (u32, u32) {
        let start = (n * self.tile).saturating_sub(if n > 0 { self.overlap } else { 0 });
        (start, ((n + 1) * self.tile + self.overlap).min(side))
    }

    fn bounds(&self, level: u32, column: u32, row: u32) -> ((u32, u32), (u32, u32)) {
        let (w, h) = self.size_at(level);
        (self.span(column, w), self.span(row, h))
    }
}

/// The page of the Gallery's datasets shown with `card_types`.
async fn listed(gallery: &Thing, card_types: &[&str]) -> Vec<Value> {
    let page: Value = (gallery
        .run("list_data", json!({"card_types": card_types}))
        .await)
        .unwrap();
    page["entries"].as_array().expect("its entries").clone()
}

/// What `client` fetches at `link`: its bytes and its type.
async fn fetched(client: &Client, link: &str) -> (Vec<u8>, String) {
    let answer = wait::within(link, NET, client.get(link)).await.unwrap();
    let answer = answer.unwrap_or_else(|e| panic!("{link}: {e}"));
    let kind = answer.header("content-type").unwrap_or_default().to_owned();
    (answer.bytes().to_vec(), kind)
}

/// Each of `places`, less their mean less the mean of `truth`: where the stitch put each, as
/// far as the truth goes, a mosaic's place being its own.
fn off(places: &[PointPx], truth: &[PointPx]) -> Vec<f64> {
    let n = places.len() as f64;
    let mean = |pick: fn(&PointPx) -> f64, of: &[PointPx]| of.iter().map(pick).sum::<f64>() / n;
    let (dx, dy) = (
        mean(|p| p.x, places) - mean(|p| p.x, truth),
        mean(|p| p.y, places) - mean(|p| p.y, truth),
    );
    (places.iter().zip(truth))
        .map(|(p, t)| (p.x - t.x - dx).hypot(p.y - t.y - dy))
        .collect()
}

/// The places the table of tiles, `csv`, gives in its columns `x` and `y`, in its rows'
/// order: where the stitch put each tile, or where the stage did.
fn placed(csv: &str, x: &str, y: &str) -> Vec<PointPx> {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
    let column = |name: &str| header.iter().position(|h| *h == name).expect(name);
    let (x, y) = (column(x), column(y));
    lines
        .map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            PointPx::new(cells[x].parse().unwrap(), cells[y].parse().unwrap())
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_simulated_scan_stitched_through_the_server_is_a_gallery_card_its_tiles_beside_its_link()
{
    let mut server = Server::builder()
        .named("stitched")
        .simulated()
        .illumination("sim-light")
        .seed(|root| {
            root.write(Path::new("settings").join("device.sim-camera.json"), CAMERA)?;
            root.write(Path::new("settings").join("device.sim-stage.json"), STAGE)?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = client.thing("simulation").await.unwrap();
    simulation.write("sample_type", "tissue").await.unwrap();
    let set = calibrated(&client, &simulation).await;
    let truths: Value = simulation.read("truths").await.unwrap();
    let m: [[f64; 2]; 2] = serde_json::from_value(truths["image_to_stage"].clone()).unwrap();
    let visits = scanned(&client, &simulation, m).await;
    drop((client, simulation));
    tokio::task::block_in_place(|| server.kill());
    let scan = written(server.data_root(), &visits, &set, m);
    tokio::task::block_in_place(|| server.restart()).unwrap();
    let client = server.client();

    // Where each frame truly lies in a mosaic along the camera's axes: the carriage's move,
    // back through the mapping, its content moving the other way.
    let truth: Vec<PointPx> = (visits.iter())
        .map(|v| {
            let (x, y) = unmoved(
                m,
                (v.truly.0 - visits[0].truly.0, v.truly.1 - visits[0].truly.1),
            );
            PointPx::new(-x, -y)
        })
        .collect();

    // `stitch`, on the scan: a stitched image, through the set the scan names.
    let stitch = client.thing("stitch").await.unwrap();
    let result = ran(&stitch, json!({"settings": {"dataset": scan}})).await;
    let output = &result["output"];
    println!("{}", result["summary"]);
    assert_eq!(output["scan"], json!(scan), "{result}");
    assert_eq!(output["calibration"], set, "{result}");
    assert_eq!(
        output["developed"],
        json!([]),
        "developed through the set as it is"
    );
    assert_eq!(output["tiles"], 6);
    assert_eq!(
        (output["used"].as_u64(), output["missed"].as_u64()),
        (Some(7), Some(0))
    );
    let stitched: Id<Dataset> = serde_json::from_value(output["dataset"].clone()).unwrap();
    assert_eq!(result["datasets"], json!([stitched]));

    // In the Gallery, with its card: its viewer the pyramid, its downloads, its action.
    let gallery = client.thing("gallery").await.unwrap();
    let entries = listed(&gallery, &[CARD]).await;
    assert_eq!(entries.len(), 1, "{entries:#?}");
    let entry = &entries[0];
    let card = &entry["card"];
    assert_eq!(card["dataset"], json!(stitched));
    assert_eq!(
        (card["kind"].as_str(), card["name"].as_str()),
        (Some("result"), Some("tissue, stitched"))
    );
    assert_eq!(
        card["viewer"],
        json!({"type": "deep_zoom", "artifact": "mosaic.dzi"})
    );
    let link = entry["links"]["viewer"]
        .as_str()
        .expect("its viewer's link")
        .to_owned();
    assert_eq!(
        link,
        format!("/api/v1/captures/{stitched}/artifacts/mosaic.dzi")
    );
    assert!(entry["links"]["thumbnail"].is_string(), "{entry}");

    // The descriptor at its link; beside it, each tile of every level, by its name.
    let (descriptor, kind) = fetched(&client, &link).await;
    assert_eq!(kind, "application/xml");
    let descriptor = String::from_utf8(descriptor).expect("text");
    let reckoned = Reckoned {
        size: (
            attribute(&descriptor, "Width"),
            attribute(&descriptor, "Height"),
        ),
        tile: attribute(&descriptor, "TileSize"),
        overlap: attribute(&descriptor, "Overlap"),
    };
    assert_eq!(json!([reckoned.size.0, reckoned.size.1]), output["size"]);
    assert_eq!(
        reckoned.top() + 1,
        output["levels"].as_u64().unwrap() as u32
    );
    let files = format!("{}_files", link.strip_suffix(".dzi").expect("a .dzi"));
    let mut tiles = 0;
    let mut overview_level = Vec::new();
    let shown = (0..=reckoned.top())
        .rev()
        .find(|&l| {
            let (w, h) = reckoned.size_at(l);
            w.max(h) <= 2_048
        })
        .expect("a level fits");
    for level in 0..=reckoned.top() {
        let (columns, rows) = reckoned.tiles_at(level);
        for row in 0..rows {
            for column in 0..columns {
                let (jpeg, kind) =
                    fetched(&client, &format!("{files}/{level}/{column}_{row}.jpeg")).await;
                assert_eq!(kind, "image/jpeg");
                let decoded = tetera_jpeg::decode(&jpeg, 1 << 24).expect("a JPEG");
                let ((x0, x1), (y0, y1)) = reckoned.bounds(level, column, row);
                assert_eq!(
                    (decoded.width(), decoded.height()),
                    (x1 - x0, y1 - y0),
                    "level {level}'s tile ({column}, {row})"
                );
                if level == shown {
                    overview_level.push(((x0, y0), decoded));
                }
                tiles += 1;
            }
        }
        // None past its last, either way.
        let past = format!("{files}/{level}/{columns}_0.jpeg");
        let refused = client
            .get(&past)
            .await
            .expect_err("no tile past the last column");
        assert_eq!(refused.status(), Some(404), "{past}");
    }
    assert_eq!(Some(tiles), output["pyramid_tiles"].as_u64());

    // The card's first download, the overview: the level that fits, as its tiles make it.
    let downloads = entry["links"]["downloads"]
        .as_array()
        .expect("its downloads");
    let overview_link = downloads[0].as_str().unwrap();
    assert!(
        overview_link.ends_with("/artifacts/overview.jpg"),
        "{overview_link}"
    );
    let (overview, kind) = fetched(&client, overview_link).await;
    assert_eq!(kind, "image/jpeg");
    let overview = tetera_jpeg::decode(&overview, 1 << 26).expect("a JPEG");
    let (w, h) = reckoned.size_at(shown);
    assert_eq!((overview.width(), overview.height()), (w, h));
    let (mut sum, mut n) = (0u64, 0u64);
    for ((x0, y0), tile) in &overview_level {
        for y in 0..tile.height() {
            for x in 0..tile.width() {
                for c in 0..3 {
                    let a = tile.samples()[((y * tile.width() + x) * 3 + c) as usize];
                    let at = (((y0 + y) * w + x0 + x) * 3 + c) as usize;
                    sum += u64::from(a.abs_diff(overview.samples()[at]));
                    n += 1;
                }
            }
        }
    }
    let off_overview = sum as f64 / n as f64;
    assert!(
        off_overview < 4.0,
        "the overview is {off_overview:.2} from its level's tiles"
    );
    let (zip, kind) = fetched(&client, downloads[1].as_str().unwrap()).await;
    assert_eq!(
        (kind.as_str(), &zip[..4]),
        ("application/zip", &b"PK\x03\x04"[..])
    );

    // Each tile, as its table says, within a pixel of where the truths put it; the stage put
    // them up to 4 µm out.
    let tiles_link = format!("/api/v1/captures/{stitched}/artifacts/tiles.csv");
    let (csv, kind) = fetched(&client, &tiles_link).await;
    assert!(kind.starts_with("text/csv"), "{kind}");
    let csv = String::from_utf8(csv).expect("text");
    let by_stage = off(&placed(&csv, "stage_x_px", "stage_y_px"), &truth);
    let worst = by_stage.iter().copied().fold(0.0, f64::max);
    assert!(
        worst > 3.0,
        "the stage's play put no tile out: {by_stage:.3?}"
    );
    let off = off(&placed(&csv, "x_px", "y_px"), &truth);
    assert!(
        off.iter().all(|&o| o < 1.0),
        "each tile off its truth by {off:.3?}\n{csv}"
    );
    println!("each tile off its truth by {off:.3?}; where the stage put it, {by_stage:.3?}");

    // Its card's action, on the stitched image: the scan stitched again.
    let action = &card["actions"][0];
    assert_eq!(action["label"], "Stitch again", "{card}");
    let thing = client
        .thing(action["thing"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(action["action"], "run");
    let again = ran(&thing, json!({"settings": {"dataset": stitched}})).await;
    assert_eq!(again["output"]["scan"], json!(scan), "{again}");
    let entries = listed(&gallery, &[CARD]).await;
    assert_eq!(entries.len(), 2, "{entries:#?}");

    // The scan deleted, its stitched images go with it, and their tiles.
    client
        .delete(&format!("/api/v1/captures/{scan}"))
        .await
        .unwrap();
    assert!(listed(&gallery, &[CARD]).await.is_empty());
    let refused = client.get(&link).await.expect_err("the descriptor is gone");
    assert_eq!(refused.status(), Some(404));
}
