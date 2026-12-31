//! Through the test kit (P1.16): the workspace's own server on the simulator, with Checkpoint
//! C's camera conditions (P3.08) and the simulated light (P3.13), and a flat taken where two
//! of the slide's specks overlap in the image, as Checkpoint C's run met them (P3.11): a speck
//! at the flat's first place, and another at its second, a place along x, whose shadow falls
//! on the first's. The place is found from the `simulation` Thing's truths, the specks about
//! the frame read as the stage moves, and the overlap's spot set in the frame's middle cell.
//! There, with the third place turned off, the flat keeps the overlap's shade, as its two
//! places agree that the light is less there, and the live view of the empty slide shows it,
//! a brighter cell; on the flat's defaults, its three places, it keeps none, and the view is
//! even to 2 % (P3.14). In real time, on the devices' own clock: every wait is for a
//! condition, the kit's net only catching what would otherwise hang.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tetera_client::mjpeg::Frames;
use tetera_client::{Client, Thing};
use tetera_ext_api::core::UtcTime;
use tetera_nodes_isp::flat::FlatSettings;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// Checkpoint C's camera, as its configuration sets the simulator's (P3.11): its conditions,
/// the slide's dust among them, 20 specks a mm².
const CONDITIONS: &str = include_str!("../../../configs/checkpoint-c/device.sim-camera.json");

/// How long a workflow's run may take before the test fails rather than hangs: long, as P3.13's
/// kit test's net is, for a machine that builds while it tests. Never a measure.
const RUN_NET: Duration = Duration::from_secs(600);

/// How even the live view of the empty slide is to be: its worst cell's green within 2 % of
/// the frame's mean, as P3.14's Done-when asks.
const EVEN: f64 = 0.02;

/// The cells the live view is judged over, pixels each way, as the flat's own judgement's.
const CELL: usize = 32;

/// How near two places' shades must be for the flat to take their mean, a share of the
/// light: its own `MOVED`.
const AGREE: f64 = 0.03;

/// How bright the live view's spot is reckoned to be, at least, for a place to be taken: its
/// cell's excess over the frame's mean once a flat of two places has divided, three times
/// the evenness asked, so that the spot is plain.
const SPOT: f64 = 0.06;

/// How near a speck at the second place must come to one at the first, moved back by the
/// second place's distance, for the two to be tried as overlapping, µm.
const NEAR: f64 = 16.0;

/// How far from the spot no other speck may lie at any place, µm: beyond the reach of the
/// largest speck's shadow, four of its σ of 6 µm, and the cell's half diagonal.
const CLEAR: f64 = 40.0;

/// The step between the scan's reads of the truths, µm, along x and along y: within the box
/// that each read lists the specks of, the frame's, turned, 482 × 447 µm.
const STEP: f64 = 400.0;

/// How far either way of the origin along x the scan looks for a first place's speck, µm.
const REACH: f64 = 1_600.0;

/// The most rows of the scan, along y, from the origin's outward, either side by turns.
const ROWS: usize = 15;

/// A speck of the slide's dust, as the truths list it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Speck {
    /// Its middle on the slide, µm, in the stage's coordinates.
    x: f64,
    /// Its middle's y.
    y: f64,
    /// Its shadow's σ, µm.
    radius: f64,
    /// How much of the light it stops at its middle.
    depth: f64,
}

impl Speck {
    /// As the truths' `json` gives it.
    fn of(json: &Value) -> Speck {
        let number = |v: &Value| v.as_f64().unwrap_or_else(|| panic!("a number, not {v}"));
        Speck {
            x: number(&json["centre"]["x"]),
            y: number(&json["centre"]["y"]),
            radius: number(&json["radius"]),
            depth: number(&json["depth"]),
        }
    }

    /// It, `by` µm along x.
    fn along(self, by: f64) -> Speck {
        Speck {
            x: self.x + by,
            ..self
        }
    }

    /// How far its middle is from `at`, µm.
    fn from(&self, at: (f64, f64)) -> f64 {
        (self.x - at.0).hypot(self.y - at.1)
    }

    /// The share of the light it stops at `at` on the slide, seen by pixels of `pixel` µm: the
    /// simulator's shadow, a Gaussian as wide as the pixel blurs it, and as much shallower.
    fn stops(&self, at: (f64, f64), pixel: f64) -> f64 {
        let r2 = self.radius * self.radius;
        let s2 = r2 + pixel * pixel / 12.0;
        let d2 = (at.0 - self.x).powi(2) + (at.1 - self.y).powi(2);
        self.depth * r2 / s2 * (-d2 / (2.0 * s2)).exp()
    }
}

/// How the frame lies on the slide, as the truths give it.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    /// A pixel's side on the slide, µm.
    pixel: f64,
    /// The stage's move, µm, for the image to move a pixel along its rows, then one down its
    /// columns: `image_to_stage`. A slide's point `s` is seen at the offset `u` from the
    /// frame's middle for which `s` = the carriage − M·`u`.
    m: [[f64; 2]; 2],
    /// The frame's size, pixels.
    size: (usize, usize),
}

impl Geometry {
    /// As the truths, `truths` and the camera's, `camera`, give it.
    fn of(truths: &Value, camera: &Value) -> Geometry {
        let pixel = truths["camera"]["pixel"]
            .as_f64()
            .expect("the pixel's side");
        let m = serde_json::from_value(truths["image_to_stage"].clone()).expect("the matrix");
        let side = |name: &str| camera["view"][name].as_u64().expect("the frame's size") as usize;
        Geometry {
            pixel,
            m,
            size: (side("width"), side("height")),
        }
    }

    /// M·`u`, µm.
    fn times(&self, u: (f64, f64)) -> (f64, f64) {
        let m = &self.m;
        (m[0][0] * u.0 + m[0][1] * u.1, m[1][0] * u.0 + m[1][1] * u.1)
    }

    /// The frame's middle cell, across and down, and its middle's offset from the frame's,
    /// pixels: where the spot is set.
    fn middle_cell(&self) -> ((usize, usize), (f64, f64)) {
        let cell = (self.size.0 / 2 / CELL, self.size.1 / 2 / CELL);
        let middle = |c: usize, side: usize| (c * CELL + CELL / 2) as f64 - side as f64 / 2.0;
        (
            cell,
            (middle(cell.0, self.size.0), middle(cell.1, self.size.1)),
        )
    }

    /// The carriage, µm, that sets the slide's point `on` at the offset `u` from the frame's
    /// middle, pixels.
    fn carriage_for(&self, on: (f64, f64), u: (f64, f64)) -> (f64, f64) {
        let by = self.times(u);
        (on.0 + by.0, on.1 + by.1)
    }

    /// The live view's excess over the mean in the cell whose middle sees `centre` on the
    /// slide, at the first place, once a flat of the first two places has divided: what the
    /// flat's rule of two places keeps dark of `first`'s shadow and `second`'s, moved back by
    /// the second place's distance, `f`, and the empty slide's `f / (1 − f)` there, its
    /// pixels' mean. The rule: the places' mean where they agree within [`AGREE`], else the
    /// brighter's.
    fn excess(&self, first: &Speck, second: &Speck, centre: (f64, f64)) -> f64 {
        let half = CELL as f64 / 2.0;
        let mut sum = 0.0;
        for j in 0..CELL {
            for i in 0..CELL {
                let by = self.times((i as f64 + 0.5 - half, j as f64 + 0.5 - half));
                let at = (centre.0 - by.0, centre.1 - by.1);
                let (a, b) = (first.stops(at, self.pixel), second.stops(at, self.pixel));
                let kept = if (a - b).abs() <= AGREE {
                    (a + b) / 2.0
                } else {
                    a.min(b)
                };
                sum += kept / (1.0 - kept);
            }
        }
        sum / (CELL * CELL) as f64
    }

    /// Where on the slide, within 8 µm of the middle between `first` and `second`, moved back
    /// as for [`Geometry::excess`], a cell's excess is most: there, and the excess.
    fn deepest(&self, first: &Speck, second: &Speck) -> ((f64, f64), f64) {
        let middle = ((first.x + second.x) / 2.0, (first.y + second.y) / 2.0);
        let mut best = (middle, 0.0);
        for j in -8..=8 {
            for i in -8..=8 {
                let at = (middle.0 + f64::from(i), middle.1 + f64::from(j));
                let excess = self.excess(first, second, at);
                if excess > best.1 {
                    best = (at, excess);
                }
            }
        }
        best
    }
}

/// A flat's first place where two of the slide's specks overlap in the image.
#[derive(Debug, Clone, Copy)]
struct Overlap {
    /// The speck at the first place.
    first: Speck,
    /// The speck at the second, where it lies on the slide.
    second: Speck,
    /// The spot's middle on the slide, at the first place, µm: the middle cell's.
    spot: (f64, f64),
    /// How bright the live view's spot is reckoned to be, its cell's excess, with a flat of
    /// the first two places.
    excess: f64,
    /// The carriage at the first place, µm, that sets the spot in the frame's middle cell.
    carriage: (f64, f64),
}

/// The Thing `id` of the server `client` reaches.
async fn thing(client: &Client, id: &str) -> Thing {
    let found = client.thing(id).await;
    found.unwrap_or_else(|e| panic!("there is no Thing `{id}`: {e}"))
}

/// Moves `stage` to `to`, x and y, µm, and waits until it is still there.
async fn move_to(stage: &Thing, to: (f64, f64)) {
    let moved = stage.run::<Value>("move_absolute", json!({"x": to.0, "y": to.1}));
    wait::within("a move", NET, moved).await.unwrap().unwrap();
}

/// The specks of the slide's dust about the frame now, as the truths list them.
async fn specks(simulation: &Thing) -> Vec<Speck> {
    let truths: Value = simulation.read("truths").await.unwrap();
    let listed = truths["camera"]["slide_dust"]
        .as_array()
        .expect("the slide's dust");
    listed.iter().map(Speck::of).collect()
}

/// Whether nothing but `overlap`'s specks shades its spot at the flat's three places, the
/// second `second` µm along x from the first and the third `third` µm along y: at the first,
/// its first speck alone, at the second its second alone, and at the third none. Each read
/// from the truths with the carriage there.
async fn clear(
    stage: &Thing,
    simulation: &Thing,
    overlap: &Overlap,
    second: f64,
    third: f64,
) -> bool {
    let (c, spot) = (overlap.carriage, overlap.spot);
    let places = [
        ((0.0, 0.0), vec![overlap.first]),
        ((second, 0.0), vec![overlap.second]),
        ((0.0, third), vec![]),
    ];
    for (by, alone) in places {
        move_to(stage, (c.0 + by.0, c.1 + by.1)).await;
        let there = (spot.0 + by.0, spot.1 + by.1);
        let near: Vec<Speck> = (specks(simulation).await.into_iter())
            .filter(|s| s.from(there) < CLEAR)
            .collect();
        if near != alone {
            return false;
        }
    }
    true
}

/// A flat's first place where a speck of the slide's dust and another, `second` µm along x,
/// overlap in the image, the flat's rule of two places reckoned to leave a spot of at least
/// [`SPOT`], and nothing else shades it at any of the three places, the third `third` µm
/// along y. Found from the truths: the specks about the frame read with the stage at each
/// [`STEP`] of a row along x, from −[`REACH`] to past [`REACH`] by the second place, the rows
/// from the origin's outward along y; after each row, the pairs among the specks seen so far,
/// nearest the origin first, each tried at its three places.
async fn found(
    stage: &Thing,
    simulation: &Thing,
    geometry: &Geometry,
    second: f64,
    third: f64,
) -> Overlap {
    let (_, offset) = geometry.middle_cell();
    let mut seen: Vec<Speck> = Vec::new();
    let mut tried: Vec<(Speck, Speck)> = Vec::new();
    for row in 0..ROWS {
        let side = if row % 2 == 1 { 1.0 } else { -1.0 };
        let y = side * (row.div_ceil(2) as f64) * STEP;
        let mut x = -REACH;
        while x <= REACH + second + STEP {
            move_to(stage, (x, y)).await;
            for speck in specks(simulation).await {
                if !seen.contains(&speck) {
                    seen.push(speck);
                }
            }
            x += STEP;
        }
        let mut overlaps = Vec::new();
        for first in &seen {
            for far in &seen {
                let back = far.along(-second);
                if back.from((first.x, first.y)) >= NEAR || tried.contains(&(*first, *far)) {
                    continue;
                }
                tried.push((*first, *far));
                let (spot, excess) = geometry.deepest(first, &back);
                if excess >= SPOT {
                    overlaps.push(Overlap {
                        first: *first,
                        second: *far,
                        spot,
                        excess,
                        carriage: geometry.carriage_for(spot, offset),
                    });
                }
            }
        }
        overlaps.sort_by(|a, b| {
            a.spot
                .0
                .hypot(a.spot.1)
                .total_cmp(&b.spot.0.hypot(b.spot.1))
        });
        for overlap in overlaps {
            if clear(stage, simulation, &overlap, second, third).await {
                return overlap;
            }
        }
    }
    panic!(
        "no first place in {ROWS} rows where two of the slide's specks overlap, a place apart, \
         alone: {} specks seen",
        seen.len()
    );
}

/// A live view's green, as its JPEG shows it, each sample's sRGB taken back to the light it
/// shows, over [`CELL`]-pixel cells.
#[derive(Debug, Clone)]
struct Cells {
    /// Cells across.
    across: usize,
    /// Each cell's mean against the frame's, less 1, row by row.
    off: Vec<f64>,
    /// The frame's mean, a share of full scale.
    lit: f64,
}

impl Cells {
    /// Of the JPEG `jpeg`.
    fn of(jpeg: &[u8]) -> Cells {
        let image = tetera_jpeg::decode(jpeg, 1 << 26).unwrap();
        assert_eq!(image.colour(), tetera_jpeg::Colour::Rgb);
        let (w, h) = (image.width() as usize, image.height() as usize);
        let samples = image.samples();
        let light = |v: u8| {
            let c = f64::from(v) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let mut means = Vec::new();
        for cy in 0..h / CELL {
            for cx in 0..w / CELL {
                let mut sum = 0.0;
                for y in cy * CELL..(cy + 1) * CELL {
                    for x in cx * CELL..(cx + 1) * CELL {
                        sum += light(samples[(y * w + x) * 3 + 1]);
                    }
                }
                means.push(sum / (CELL * CELL) as f64);
            }
        }
        let lit = means.iter().sum::<f64>() / means.len() as f64;
        Cells {
            across: w / CELL,
            off: means.iter().map(|m| m / lit - 1.0).collect(),
            lit,
        }
    }

    /// The cell farthest from the frame's mean, across and down, and how far, signed.
    fn worst(&self) -> ((usize, usize), f64) {
        let (mut at, mut most) = (0, 0.0f64);
        for (k, off) in self.off.iter().enumerate() {
            if off.abs() > most.abs() {
                (at, most) = (k, *off);
            }
        }
        ((at % self.across, at / self.across), most)
    }

    /// How far from the frame's mean the farthest of the cells more than `apart` cells from
    /// `at` is, either way.
    fn beyond(&self, at: (usize, usize), apart: usize) -> f64 {
        (self.off.iter().enumerate())
            .filter(|(k, _)| {
                let (x, y) = (k % self.across, k / self.across);
                x.abs_diff(at.0).max(y.abs_diff(at.1)) > apart
            })
            .map(|(_, off)| off.abs())
            .fold(0.0, f64::max)
    }
}

/// The live view's frames on its main stream, as P3.06's test of the live view looks, a frame
/// or two in, so that the stream has settled: those before were made before it opened.
async fn settled(preview: &Thing) -> Frames {
    let mut frames = preview.mjpeg("mjpeg_stream").await.unwrap();
    for _ in 0..2 {
        let first = wait::within("a frame", NET, frames.next()).await.unwrap();
        first.unwrap().expect("the stream goes on");
    }
    frames
}

/// The next frame of `frames` that is lit, its green a tenth of full scale or more, and whose
/// cells `fit`: those before it are of frames made before what changed reached the live view.
/// If none comes within the kit's net, the test fails, saying how the last frame was.
async fn until(frames: &mut Frames, what: &str, fits: impl Fn(&Cells) -> bool) -> Cells {
    let mut last: Option<((usize, usize), f64)> = None;
    let looking = wait::within(what, NET, async {
        loop {
            let frame = frames.next().await.unwrap().expect("the stream goes on");
            let cells = Cells::of(&frame);
            if cells.lit >= 0.1 && fits(&cells) {
                return cells;
            }
            last = Some(cells.worst());
        }
    });
    let found = looking.await;
    found.unwrap_or_else(|e| panic!("{e}: the last frame's worst cell, and how far: {last:?}"))
}

/// A run of the workflow `thing`, given `input`, which succeeded: its job, and what its
/// invocation logged, the job's progress among it.
async fn ran(thing: &Thing, input: Value) -> (Value, Vec<String>) {
    let mut invocation = thing.invoke("run", input).await.unwrap();
    let ended = wait::within("a workflow's run", RUN_NET, invocation.output::<Value>()).await;
    let job = ended
        .unwrap()
        .unwrap_or_else(|e| panic!("the run failed: {e}"));
    assert_eq!(job["state"], "succeeded", "{job}");
    let log = (invocation.record().log.iter())
        .map(|l| l.message.clone())
        .collect();
    (job, log)
}

/// How long `job` ran, s, by the service's clock, from its start to its end.
fn took(job: &Value) -> f64 {
    let at = |field: &str| -> UtcTime {
        serde_json::from_value(job[field].clone()).unwrap_or_else(|e| panic!("{field}: {e}"))
    };
    at("ended").nanos_since(at("started")) as f64 / 1e9
}

/// Switches `illumination`'s light on or off, at the level it has.
async fn switch(illumination: &Thing, on: bool) {
    let said: bool = (illumination.run("set_led", json!({"led_on": on})).await).unwrap();
    assert_eq!(said, on);
}

/// Takes the slide off the stage, or puts it back.
async fn slide(simulation: &Thing, on: bool) {
    let action = if on { "load_sample" } else { "remove_sample" };
    simulation.run::<Value>(action, json!({})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flat_where_two_specks_overlap_keeps_a_spot_with_two_places_and_none_with_three() {
    // The simulator as Checkpoint C sets its camera, with the stage's own travel, so that each
    // place is a full place from the first: no end of travel holds it short.
    let server = Server::builder()
        .named("flat-three-places")
        .simulated()
        .illumination("sim-light")
        .seed(|root| {
            root.write(
                Path::new("settings").join("device.sim-camera.json"),
                CONDITIONS,
            )?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let [stage, simulation, camera, illumination, preview, flat, dark] = [
        "stage",
        "simulation",
        "camera",
        "illumination",
        "preview",
        "flat",
        "dark",
    ]
    .map(|id| thing(&client, id));
    let (stage, simulation, camera) = (stage.await, simulation.await, camera.await);
    let (illumination, preview) = (illumination.await, preview.await);
    let (flat, dark) = (flat.await, dark.await);

    // What the app says `flat` does, and its third place, its default kept.
    let said = flat.description().description.clone().unwrap_or_default();
    assert!(said.contains("at three places on the slide"), "{said}");
    let defaults = FlatSettings::default();
    let (second, third) = (defaults.second_place_um, defaults.third_place_um);
    assert_eq!(flat.read::<f64>("third_place_um").await.unwrap(), third);

    // Clear glass, with the slide's dust on it, as Checkpoint C's step 4 takes its flats.
    simulation.write("sample_type", "glass").await.unwrap();
    let truths: Value = simulation.read("truths").await.unwrap();
    let camera_truth: Value = simulation.read("camera_truth").await.unwrap();
    let geometry = Geometry::of(&truths, &camera_truth);
    let overlap = found(&stage, &simulation, &geometry, second, third).await;
    let (cell, _) = geometry.middle_cell();
    println!(
        "the first place: the carriage at {:?}, the spot at {:?} on the slide in cell {cell:?}, \
         reckoned at {:+.2} % with two places: {overlap:?}",
        overlap.carriage,
        overlap.spot,
        100.0 * overlap.excess
    );
    move_to(&stage, overlap.carriage).await;

    // Two places, the third turned off: the flat waits for its dark, taken at its exposure.
    let input = json!({"settings": {"third_place_um": 0.0}});
    let (two, log) = ran(&flat, input).await;
    let report = &two["result"]["output"]["report"];
    assert_eq!(report["levels"].as_array().map(Vec::len), Some(2), "{two}");
    let named = |log: &[String], what: &str| log.iter().any(|line| line.contains(what));
    assert!(named(&log, "at its first place"), "{log:?}");
    assert!(
        named(&log, &format!("at its second place, {second} µm along x")),
        "{log:?}"
    );
    assert!(!named(&log, "third place"), "{log:?}");
    let exposure = report["exposure_ms"].as_f64().expect("its exposure");
    camera.write("exposure", exposure).await.unwrap();
    switch(&illumination, false).await;
    let (darks, _) = ran(&dark, json!({})).await;
    assert_eq!(darks["result"]["output"]["flat_applies"], true, "{darks}");
    switch(&illumination, true).await;

    // The live view of the empty slide: even but for the overlap's spot, a cell brighter, as
    // the flat is darker there.
    slide(&simulation, false).await;
    let mut frames = settled(&preview).await;
    let spotted = until(
        &mut frames,
        "the two places' spot, the rest even",
        |cells| {
            let (at, off) = cells.worst();
            off > EVEN && cells.beyond(at, 2) <= EVEN
        },
    )
    .await;
    drop(frames);
    let (at, spot) = spotted.worst();
    assert!(
        at.0.abs_diff(cell.0).max(at.1.abs_diff(cell.1)) <= 1,
        "the spot is in cell {at:?}, not by {cell:?}: {overlap:?}"
    );

    // Three places, on the flat's defaults: its exposure the camera's, whose dark is taken, so
    // that it applies at once.
    slide(&simulation, true).await;
    let (three, log) = ran(&flat, json!({})).await;
    let output = &three["result"]["output"];
    assert_eq!(output["applies"], true, "{three}");
    let report = &output["report"];
    assert_eq!(
        report["levels"].as_array().map(Vec::len),
        Some(3),
        "{three}"
    );
    assert_eq!(report["exposure_ms"].as_f64(), Some(exposure), "{three}");
    assert!(
        named(&log, &format!("at its third place, {third} µm along y")),
        "{log:?}"
    );
    slide(&simulation, false).await;
    let mut frames = settled(&preview).await;
    let even = until(&mut frames, "the live view even to 2 %", |cells| {
        cells.worst().1.abs() < EVEN
    })
    .await;
    let (worst, off) = even.worst();
    println!(
        "the empty slide's worst cell: {:+.2} % at {at:?} with two places, {:+.2} % at {worst:?} \
         with three; the flat took {:.1} s with two places and {:.1} s with three, its moved \
         share {} and {}",
        100.0 * spot,
        100.0 * off,
        took(&two),
        took(&three),
        two["result"]["output"]["report"]["moved"],
        report["moved"]
    );
}
