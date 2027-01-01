//! The live stitching preview (P4.05) on synthetic scans, in the test's own process: P4.03's
//! synthetic slide cut into tiles at known places, each written to the in-memory store as a
//! scan's frame, one at a time, with the stage position that the scan's camera–stage mapping
//! takes back to its place; the live mosaic read as the follower draws it, or as a request
//! catches it up.
//!
//! Each tile lies where its stage position puts it, −M⁻¹ · s, M the mapping, however the camera
//! is turned, and the drawing shows the slide there; a stack's site is shown by the plane the
//! stitching takes; a frame that can't be read or placed is passed by, one whose reading panics
//! too, and the follower goes on past a panic of its own; the last few scans are kept after
//! they finish, and a deleted one is forgotten.

use serde_json::json;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{
    Affine2, Clock, ErrorKind, Frame, FrameLayout, FramePool, Id, ManualClock, PixelFormat,
    PointPx, Result, StagePos, Um, VectorPx,
};
use tetera_ext_api::data::record::{Plane, Site};
use tetera_ext_api::data::{
    Artifact, Change, Dataset, DatasetKind, DatasetReader, DatasetSpec, DatasetWriter, FrameEntry,
    FrameRecord, FrameShape, MemoryStore, Page, Place, Project, Query, Store,
};
use tetera_imaging::{Image, Resize, resize};
use tetera_stitch::live::{Drawing, KEPT, LONGEST, Live, Said};
use tetera_stitch::scan::Scan;
use tetera_stitch::synthetic::{Grid, Random, Synthetic};
use tetera_testkit::wait::until_blocking;

/// The safety net: past it a test fails rather than hangs. Never a measure.
const NET: Duration = Duration::from_secs(60);

/// The camera's pixel, µm: the mapping's scale.
const PIXEL: f64 = 0.25;

/// Where the stage reads at the scan's first place, µm: far from 0, as on a slide.
const ORIGIN: (f64, f64) = (2_000.0, 1_500.0);

/// A frame's size: 480 × 360, so that a row of 7 is past [`LONGEST`] twice over.
const TILE: (u32, u32) = (480, 360);

/// The camera–stage mapping of a camera turned `degrees` on its mount, and mirrored if
/// `mirrored`: P3.02's matrix, the stage's move that moves the image's content by a pixel, the
/// stage's axes against the camera's as the simulator's are. With an offset no place reads.
fn mapping(degrees: f64, mirrored: bool) -> Affine2<Pixels, Micrometres> {
    let (s, c) = degrees.to_radians().sin_cos();
    let p = -PIXEL;
    if mirrored {
        Affine2::new(p * c, p * s, 17.0, p * s, -p * c, -4.0)
    } else {
        Affine2::new(p * c, -p * s, 17.0, p * s, p * c, -4.0)
    }
}

/// Where the stage reads when the camera takes the slide at `at`, in the mosaic's pixels,
/// through `mapping`: the field moved by `at`, its content moved back by it.
fn stage_for(mapping: &Affine2<Pixels, Micrometres>, at: PointPx) -> StagePos {
    let moved = mapping.apply_vector(VectorPx::new(-at.x, -at.y));
    StagePos::new(Um(ORIGIN.0 + moved.x), Um(ORIGIN.1 + moved.y), Um(0.0))
}

/// `columns × rows` tiles of P4.03's slide, 35 % apart, as P4.01's scans are, the stage
/// `error` pixels out (σ).
fn slide(columns: usize, rows: usize, error: f64) -> Synthetic {
    let grid = Grid {
        columns,
        rows,
        size: TILE,
        overlap: 0.35,
        stage_error: error,
        ..Grid::default()
    };
    grid.scan()
}

/// The tiles of a grid of `columns`, in the order a snake visits them: each's number in the
/// grid, its column and its row.
fn snake(columns: usize, rows: usize) -> Vec<(usize, u32, u32)> {
    (0..columns * rows)
        .map(|k| {
            let row = k / columns;
            let along = k % columns;
            let column = if row.is_multiple_of(2) {
                along
            } else {
                columns - 1 - along
            };
            (row * columns + column, column as u32, row as u32)
        })
        .collect()
}

/// `tile`, 8-bit RGB, as a camera's frame.
fn frame(tile: &Image<u8>) -> Frame {
    let layout = FrameLayout::new(PixelFormat::Rgb8, tile.width(), tile.height()).unwrap();
    let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
    let mut frame = pool.take().unwrap();
    let row = tile.width() as usize * 3;
    for (y, line) in frame.data_mut().chunks_mut(layout.stride).enumerate() {
        line[..row].copy_from_slice(&tile.row(y as u32)[..row]);
    }
    frame.freeze()
}

/// A tile of one grey, `value`.
fn grey(size: (u32, u32), value: u8) -> Image<u8> {
    Image::filled(size.0, size.1, 3, value).unwrap()
}

/// Site `index`, at `column` and `row`.
fn site(index: u32, column: u32, row: u32) -> Site {
    Site {
        index,
        column: Some(column),
        row: Some(row),
    }
}

/// A scan being written, a frame at a time.
struct Scanning {
    writer: Box<dyn DatasetWriter>,
    id: Id<Dataset>,
    mapping: Option<Affine2<Pixels, Micrometres>>,
}

impl Scanning {
    /// A scan of RGB frames of `size`, begun in `store`, taken with `mapping` if it is some,
    /// its metadata `metadata`.
    fn begin(
        store: &dyn Store,
        size: (u32, u32),
        mapping: Option<Affine2<Pixels, Micrometres>>,
        metadata: serde_json::Value,
    ) -> Self {
        let project = store.ensure_project("Live").unwrap();
        let shape = FrameShape::new(PixelFormat::Rgb8, size.0, size.1).unwrap();
        let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
        spec.camera_to_stage = mapping;
        spec.metadata = metadata;
        let writer = store.begin(project.id, spec).unwrap();
        let id = writer.id();
        Self {
            writer,
            id,
            mapping,
        }
    }

    /// Writes `tile` at `site`, of `plane` if it is one, the stage at `stage`: its number.
    fn write(
        &mut self,
        tile: &Image<u8>,
        site: Site,
        plane: Option<Plane>,
        stage: Option<StagePos>,
    ) -> u64 {
        let record = FrameRecord {
            stage,
            place: Place {
                site: Some(site),
                plane,
                ..Place::default()
            },
            ..FrameRecord::default()
        };
        self.writer.write(&frame(tile), record).unwrap()
    }

    /// Where the stage reads when the camera takes the slide at `at`, through its mapping.
    fn stage(&self, at: PointPx) -> StagePos {
        stage_for(&self.mapping.expect("a scan taken with a mapping"), at)
    }

    /// Writes `tile` at `site`, the stage where the mapping puts the slide at `at`.
    fn at(&mut self, tile: &Image<u8>, site: Site, at: PointPx) -> u64 {
        let stage = self.stage(at);
        self.write(tile, site, None, Some(stage))
    }
}

/// A live preview of `store`, and what it has said.
struct Watched {
    live: Arc<Live>,
    said: Arc<Mutex<Vec<Said>>>,
}

impl Watched {
    fn new(store: Arc<dyn Store>) -> Self {
        let said = Arc::new(Mutex::new(Vec::new()));
        let told = said.clone();
        let live = Live::new(store, None, move |s| told.lock().unwrap().push(s));
        Self { live, said }
    }

    /// It, following the store.
    fn following(store: Arc<dyn Store>) -> Self {
        let watched = Self::new(store);
        watched.live.follow().unwrap();
        watched
    }

    /// What it has said of trouble.
    fn trouble(&self) -> Vec<String> {
        let said = self.said.lock().unwrap();
        (said.iter().filter(|s| s.trouble))
            .map(|s| s.text.clone())
            .collect()
    }

    /// What it has said that isn't trouble.
    fn notes(&self) -> Vec<String> {
        let said = self.said.lock().unwrap();
        (said.iter().filter(|s| !s.trouble))
            .map(|s| s.text.clone())
            .collect()
    }

    /// Scan `id`'s drawing once the follower has drawn it holding `frames` frames.
    fn holding(&self, id: Id<Dataset>, frames: u64) -> Drawing {
        let what = format!("scan {id}'s live mosaic of {frames} frames");
        until_blocking(&what, NET, || {
            (self.live.latest(id)).filter(|d| d.outline.frames >= frames)
        })
        .unwrap()
    }

    /// Scan `id`'s drawing once the follower has drawn it finished.
    fn finished(&self, id: Id<Dataset>) -> Drawing {
        let what = format!("scan {id}'s live mosaic, finished");
        until_blocking(&what, NET, || {
            (self.live.latest(id)).filter(|d| d.outline.finished)
        })
        .unwrap()
    }
}

/// The least corner of tiles at `places`, and their extent, of tiles of [`TILE`].
fn extent(places: &[PointPx], tile: (u32, u32)) -> (PointPx, (f64, f64)) {
    let min = |pick: fn(&PointPx) -> f64| places.iter().map(pick).fold(f64::INFINITY, f64::min);
    let max = |pick: fn(&PointPx) -> f64| (places.iter().map(pick)).fold(f64::MIN, f64::max);
    let least = PointPx::new(min(|p| p.x), min(|p| p.y));
    let size = (
        max(|p| p.x) - least.x + f64::from(tile.0),
        max(|p| p.y) - least.y + f64::from(tile.1),
    );
    (least, size)
}

/// How far each of `places` is from its `truth`, once the places' mean is moved to the
/// truth's: a mosaic's place being its own (P4.03's).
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

/// That `drawing` shows frames `frames`, in their order, at `places` in the mosaic's pixels,
/// where their stage positions put them, at the scale that puts them within [`LONGEST`]: its
/// scale.
fn assert_placed(drawing: &Drawing, frames: &[u64], places: &[PointPx], tile: (u32, u32)) -> f64 {
    let outline = &drawing.outline;
    let (least, size) = extent(places, tile);
    let scale = (f64::from(LONGEST) / size.0.max(size.1)).min(1.0);
    assert!(
        (outline.scale - scale).abs() < 1e-12,
        "{} not {scale}",
        outline.scale
    );
    let shown: Vec<u64> = outline.tiles.iter().map(|t| t.frame).collect();
    assert_eq!(shown, frames);
    let drawn = |n: u32| (f64::from(n) * scale).floor() as u32;
    for (placed, at) in outline.tiles.iter().zip(places) {
        let (x, y) = ((at.x - least.x) * scale, (at.y - least.y) * scale);
        assert!(
            (placed.x - x).abs() < 1e-6 && (placed.y - y).abs() < 1e-6,
            "frame {} at ({}, {}), not ({x}, {y})",
            placed.frame,
            placed.x,
            placed.y
        );
        assert_eq!(
            (placed.width, placed.height),
            (drawn(tile.0), drawn(tile.1))
        );
    }
    assert!(outline.width.max(outline.height) <= LONGEST, "{outline:?}");
    let decoded = tetera_jpeg::decode(&drawing.jpeg, 64 << 20).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (outline.width, outline.height)
    );
    scale
}

/// How far `drawing` is from the slide of `synthetic` where it says it shows it, at the worst
/// of its squares of 16 pixels: the mean of each, against the mean of the slide there, drawn
/// without noise and shrunk to the drawing's scale. `least` is where the drawing's corner lies
/// on the slide.
fn off_the_slide(drawing: &Drawing, synthetic: &Synthetic, least: PointPx) -> f64 {
    let outline = &drawing.outline;
    let decoded = tetera_jpeg::decode(&drawing.jpeg, 64 << 20).unwrap();
    let (w, h) = (outline.width, outline.height);
    let full = (
        (f64::from(w) / outline.scale).round() as u32,
        (f64::from(h) / outline.scale).round() as u32,
    );
    let slide = (synthetic.scene).tile([least.x, least.y], full, 0.0, &mut Random::new(0));
    let slide = resize(slide.view(), &Resize::new(full.0, full.1, w, h).unwrap()).unwrap();
    let mean = |samples: &[u8], x0: u32, y0: u32| {
        let mut sum = 0.0;
        for y in y0..y0 + 16 {
            for x in x0..x0 + 16 {
                sum += f64::from(samples[(y * w + x) as usize * 3]);
            }
        }
        sum / 256.0
    };
    let mut worst = 0.0f64;
    for y0 in (0..h.saturating_sub(15)).step_by(16) {
        for x0 in (0..w.saturating_sub(15)).step_by(16) {
            let off = mean(decoded.samples(), x0, y0) - mean(slide.samples(), x0, y0);
            worst = worst.max(off.abs());
        }
    }
    worst
}

#[test]
fn a_scan_written_frame_by_frame_grows_its_mosaic_each_frame_where_its_stage_puts_it() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    let watched = Watched::following(store.clone());
    let (columns, rows) = (7, 2);
    let synthetic = slide(columns, rows, 0.0);
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    let (mut frames, mut places) = (Vec::new(), Vec::new());
    let mut scale = 1.0;
    for (k, (i, column, row)) in snake(columns, rows).into_iter().enumerate() {
        let at = synthetic.frames[i].expected;
        frames.push(scan.at(&synthetic.tiles[i], site(k as u32, column, row), at));
        places.push(at);
        let drawing = watched.holding(scan.id, frames.len() as u64);
        assert_eq!(drawing.outline.frames, frames.len() as u64);
        // Drawn again as the extent grows, at the scale that puts it within the longest side.
        let now = assert_placed(&drawing, &frames, &places, TILE);
        assert!(now <= scale, "{now} after {scale}");
        scale = now;
        assert!(!drawing.outline.finished);
    }
    // 7 across, 35 % apart: past twice the longest side, each tile kept halved.
    assert!(scale < 0.5, "{scale}");
    scan.writer.finish().unwrap();
    let drawing = watched.finished(scan.id);
    assert_placed(&drawing, &frames, &places, TILE);
    let (least, _) = extent(&places, TILE);
    let off = off_the_slide(&drawing, &synthetic, least);
    assert!(off < 6.0, "the drawing is {off} from the slide");
    assert_eq!(watched.live.kept(), [scan.id]);
    assert_eq!(watched.trouble(), Vec::<String>::new());
    // Developed as a capture's preview is, the host keeping no sets, and said once.
    let notes = watched.notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("names no calibration set"), "{notes:?}");
    assert_eq!(drawing.outline.calibration, None);
}

#[test]
fn a_camera_turned_on_its_mount_draws_each_frame_where_its_stage_puts_it_uncorrelated() {
    let (columns, rows) = (3, 2);
    // The stage 10 pixels out: each tile drawn where the stage put it, not where it is.
    let synthetic = slide(columns, rows, 10.0);
    for (degrees, mirrored) in [(30.0, false), (-75.0, true), (90.0, false)] {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let store = Arc::new(MemoryStore::new(clock));
        let watched = Watched::following(store.clone());
        let mut scan = Scanning::begin(&*store, TILE, Some(mapping(degrees, mirrored)), json!({}));
        let (mut frames, mut places, mut truth) = (Vec::new(), Vec::new(), Vec::new());
        for (k, (i, column, row)) in snake(columns, rows).into_iter().enumerate() {
            let at = synthetic.frames[i].expected;
            frames.push(scan.at(&synthetic.tiles[i], site(k as u32, column, row), at));
            places.push(at);
            truth.push(synthetic.truth[i]);
        }
        let drawing = watched.holding(scan.id, frames.len() as u64);
        let scale = assert_placed(&drawing, &frames, &places, TILE);
        // No correlation: a tile is where the stage says, pixels from its truth.
        let drawn: Vec<PointPx> = (drawing.outline.tiles.iter())
            .map(|t| PointPx::new(t.x / scale, t.y / scale))
            .collect();
        let furthest = off(&drawn, &truth).into_iter().fold(0.0, f64::max);
        assert!(furthest > 5.0, "{degrees}°: {furthest}");
        assert_eq!(watched.trouble(), Vec::<String>::new(), "{degrees}°");
    }
}

#[test]
fn a_stacks_site_is_shown_by_its_middle_plane_as_the_stitching_takes_it() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    let watched = Watched::following(store.clone());
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    // Two sites side by side, each a stack of three planes taken from the top down, each
    // plane its own grey.
    let greys = [60, 120, 180];
    let mut shown = Vec::new();
    for (index, at) in [(0u32, 0.0), (1, 312.0)] {
        for (p, grey_of) in greys.iter().enumerate() {
            let plane = Plane {
                index: p as u32,
                offset: Um(1.0 - p as f64),
            };
            let stage = scan.stage(PointPx::new(at, 0.0));
            let tile = grey(TILE, *grey_of);
            let frame = scan.write(&tile, site(index, index, 0), Some(plane), Some(stage));
            let drawing = watched.holding(scan.id, frame + 1);
            let tiles: Vec<u64> = drawing.outline.tiles.iter().map(|t| t.frame).collect();
            // The middle of the planes so far, by their offsets: the upper of two.
            let middle = match p {
                0 | 1 => frame - p as u64,
                _ => frame - 1,
            };
            assert_eq!(tiles, [shown.clone(), vec![middle]].concat(), "plane {p}");
        }
        shown.push(u64::from(index) * 3 + 1);
    }
    scan.writer.finish().unwrap();
    let drawing = watched.finished(scan.id);
    let stitched = Scan::read(&*store.read(scan.id).unwrap()).unwrap();
    let by_stitching: Vec<u64> = stitched.tiles.iter().map(|t| t.frame).collect();
    let live: Vec<u64> = drawing.outline.tiles.iter().map(|t| t.frame).collect();
    assert_eq!(live, by_stitching);
    assert_eq!(live, [1, 4]);
    // And the drawing shows the middle plane's grey, in each site's own part.
    let decoded = tetera_jpeg::decode(&drawing.jpeg, 64 << 20).unwrap();
    let w = decoded.width() as usize;
    for placed in &drawing.outline.tiles {
        let (x, y) = (
            (placed.x + f64::from(placed.width) / 4.0) as usize,
            (placed.y + f64::from(placed.height) / 2.0) as usize,
        );
        let v = decoded.samples()[(y * w + x) * 3];
        assert!(v.abs_diff(120) <= 3, "frame {}: {v}", placed.frame);
    }
}

/// How a [`Flawed`] store's readers fail.
#[derive(Default)]
struct Flaws {
    /// Frames whose pixels can't be read.
    unreadable: BTreeSet<u64>,
    /// Frames whose pixels panic being read.
    panicking: BTreeSet<u64>,
    /// Whether the next listing of frames panics.
    listing: AtomicBool,
    /// Whether the next listing of frames fails.
    failing: AtomicBool,
}

/// The in-memory store, its readers flawed as [`Flaws`] says.
struct Flawed {
    store: MemoryStore,
    flaws: Arc<Flaws>,
}

impl Store for Flawed {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.store.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.store.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.store.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        self.store.begin(project, spec)
    }

    fn list(&self, query: &Query) -> Result<Page> {
        self.store.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.store.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        let reader = self.store.read(id)?;
        let flaws = self.flaws.clone();
        Ok(Box::new(FlawedReader { reader, flaws }))
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.store.delete(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        self.store.subscribe()
    }
}

/// A reader of a [`Flawed`] store.
struct FlawedReader {
    reader: Box<dyn DatasetReader>,
    flaws: Arc<Flaws>,
}

impl DatasetReader for FlawedReader {
    fn dataset(&self) -> &Dataset {
        self.reader.dataset()
    }

    fn spec(&self) -> &DatasetSpec {
        self.reader.spec()
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        if self.flaws.listing.swap(false, Ordering::SeqCst) {
            panic!("the frames' entries panicked being listed, on purpose");
        }
        if self.flaws.failing.swap(false, Ordering::SeqCst) {
            return Err(tetera_ext_api::core::Error::internal(
                "the frames' entries couldn't be listed, on purpose",
            ));
        }
        self.reader.frames(from, count)
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        if self.flaws.unreadable.contains(&index) {
            return Err(tetera_ext_api::core::Error::internal(format!(
                "frame {index}'s file is gone, on purpose"
            )));
        }
        if self.flaws.panicking.contains(&index) {
            panic!("frame {index}'s pixels panicked being read, on purpose");
        }
        self.reader.pixels(index)
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        self.reader.artifacts()
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        self.reader.artifact_bytes(id)
    }
}

/// A flawed in-memory store, as `flaws` says.
fn flawed(flaws: Flaws) -> (Arc<Flawed>, Arc<Flaws>) {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let flaws = Arc::new(flaws);
    let store = MemoryStore::new(clock);
    let flawed = Arc::new(Flawed {
        store,
        flaws: flaws.clone(),
    });
    (flawed, flaws)
}

#[test]
fn a_frame_that_cant_be_read_or_placed_is_passed_by_and_the_mosaic_goes_on() {
    let (store, _) = flawed(Flaws {
        unreadable: BTreeSet::from([1]),
        panicking: BTreeSet::from([4]),
        ..Flaws::default()
    });
    let watched = Watched::following(store.clone());
    let (columns, rows) = (3, 2);
    let synthetic = slide(columns, rows, 0.0);
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    let (mut frames, mut places) = (Vec::new(), Vec::new());
    for (k, (i, column, row)) in snake(columns, rows).into_iter().enumerate() {
        let at = synthetic.frames[i].expected;
        let site = site(k as u32, column, row);
        // Frame 3 with no stage position: it can't be placed.
        let frame = if k == 3 {
            scan.write(&synthetic.tiles[i], site, None, None)
        } else {
            scan.at(&synthetic.tiles[i], site, at)
        };
        if ![1, 3, 4].contains(&frame) {
            frames.push(frame);
            places.push(at);
        }
        let drawing = watched.holding(scan.id, frame + 1);
        assert_placed(&drawing, &frames, &places, TILE);
    }
    scan.writer.finish().unwrap();
    let drawing = watched.finished(scan.id);
    assert_placed(&drawing, &frames, &places, TILE);
    let passed: Vec<(u64, &str)> = (drawing.outline.passed.iter())
        .map(|p| (p.frame, p.why.as_str()))
        .collect();
    assert_eq!(passed.len(), 3, "{passed:?}");
    assert_eq!(passed[0].0, 1);
    assert!(passed[0].1.contains("can't be read") && passed[0].1.contains("gone"));
    assert_eq!(passed[1].0, 3);
    assert!(passed[1].1.contains("no stage position"), "{}", passed[1].1);
    assert_eq!(passed[2].0, 4);
    assert!(passed[2].1.contains("panicked"), "{}", passed[2].1);
    let trouble = watched.trouble();
    assert_eq!(trouble.len(), 3, "{trouble:?}");
    assert!(
        trouble.iter().all(|t| t.contains("is passed by")),
        "{trouble:?}"
    );
}

#[test]
fn a_panic_of_the_followers_own_is_said_and_it_goes_on_following() {
    let (store, flaws) = flawed(Flaws::default());
    let watched = Watched::following(store.clone());
    let synthetic = slide(3, 1, 0.0);
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    let first = scan.at(
        &synthetic.tiles[0],
        site(0, 0, 0),
        synthetic.frames[0].expected,
    );
    watched.holding(scan.id, first + 1);
    // The next catching up panics listing the frames.
    flaws.listing.store(true, Ordering::SeqCst);
    scan.at(
        &synthetic.tiles[1],
        site(1, 1, 0),
        synthetic.frames[1].expected,
    );
    let what = "the follower's panic said";
    until_blocking(what, NET, || {
        (watched.trouble().iter().any(|t| t.contains("panicked"))).then_some(())
    })
    .unwrap();
    // It goes on: the next frame brings both.
    scan.at(
        &synthetic.tiles[2],
        site(2, 2, 0),
        synthetic.frames[2].expected,
    );
    let drawing = watched.holding(scan.id, 3);
    let places: Vec<PointPx> = synthetic.frames.iter().map(|f| f.expected).collect();
    assert_placed(&drawing, &[0, 1, 2], &places, TILE);
    let trouble = watched.trouble();
    assert_eq!(trouble.len(), 1, "{trouble:?}");
    assert!(trouble[0].contains("on purpose"), "{trouble:?}");
}

#[test]
fn a_store_that_cant_list_a_scans_frames_is_said_and_the_last_drawing_stays() {
    let (store, flaws) = flawed(Flaws::default());
    let watched = Watched::following(store.clone());
    let synthetic = slide(3, 1, 0.0);
    let places: Vec<PointPx> = synthetic.frames.iter().map(|f| f.expected).collect();
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    let first = scan.at(&synthetic.tiles[0], site(0, 0, 0), places[0]);
    watched.holding(scan.id, first + 1);
    // The next catching up can't list the frames.
    flaws.failing.store(true, Ordering::SeqCst);
    scan.at(&synthetic.tiles[1], site(1, 1, 0), places[1]);
    let what = "the store's failing said";
    until_blocking(what, NET, || {
        let trouble = watched.trouble();
        (trouble
            .iter()
            .any(|t| t.contains("couldn't read what the store has added")))
        .then_some(())
    })
    .unwrap();
    // The scan still followed, its last drawing kept; and the next frame brings both.
    let kept = watched.live.latest(scan.id).expect("its last drawing");
    assert!(kept.outline.frames >= 1, "{:?}", kept.outline);
    scan.at(&synthetic.tiles[2], site(2, 2, 0), places[2]);
    let drawing = watched.holding(scan.id, 3);
    assert_placed(&drawing, &[0, 1, 2], &places, TILE);
    let trouble = watched.trouble();
    assert_eq!(trouble.len(), 1, "{trouble:?}");
    assert!(trouble[0].contains("on purpose"), "{trouble:?}");
}

#[test]
fn a_scan_that_cant_be_placed_has_no_live_mosaic_and_says_why() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    let watched = Watched::following(store.clone());
    let tile = grey(TILE, 100);
    // No camera–stage mapping, and one that can't be undone.
    let singular = Affine2::new(0.5, 1.0, 0.0, 0.25, 0.5, 0.0);
    let cases = [
        (None, "without a camera–stage mapping"),
        (Some(singular), "can't be undone"),
    ];
    for (mapping, why) in cases {
        let mut scan = Scanning::begin(&*store, TILE, mapping, json!({}));
        let stage = StagePos::new(Um(10.0), Um(20.0), Um(0.0));
        scan.write(&tile, site(0, 0, 0), None, Some(stage));
        for _ in 0..2 {
            let refused = watched.live.drawing(scan.id).unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::NotFound);
            assert!(refused.message().contains(why), "{refused}");
        }
        scan.writer.finish().unwrap();
    }
    let what = "both refusals kept";
    until_blocking(what, NET, || (watched.live.kept().len() == 2).then_some(())).unwrap();
    // Each said once, as trouble.
    let trouble = watched.trouble();
    assert_eq!(trouble.len(), 2, "{trouble:?}");
    assert!(
        trouble[0].contains("without a camera–stage mapping"),
        "{trouble:?}"
    );
    assert!(trouble[1].contains("can't be undone"), "{trouble:?}");
}

#[test]
fn the_last_few_scans_are_kept_after_they_finish_and_a_deleted_one_is_forgotten() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    let watched = Watched::following(store.clone());
    let small = (48, 36);
    let tile = grey(small, 90);
    let one = |store: &MemoryStore| {
        let mut scan = Scanning::begin(store, small, Some(mapping(0.0, false)), json!({}));
        scan.at(&tile, site(0, 0, 0), PointPx::ORIGIN);
        scan
    };
    // One scan written throughout, and KEPT + 2 that finish, one after another.
    let writing = one(&store);
    let mut finished = Vec::new();
    for _ in 0..KEPT + 2 {
        let mut scan = one(&store);
        scan.writer.finish().unwrap();
        finished.push(scan.id);
        watched.finished(scan.id);
    }
    let mut kept: Vec<Id<Dataset>> = [vec![writing.id], finished[2..].to_vec()].concat();
    kept.sort();
    assert_eq!(watched.live.kept(), kept);
    for first in &finished[..2] {
        let gone = watched.live.drawing(*first).unwrap_err();
        assert_eq!(gone.kind(), ErrorKind::NotFound);
        assert!(gone.message().contains("isn't among the last 4"), "{gone}");
    }
    assert!(watched.live.drawing(writing.id).is_ok());
    // A kept scan deleted is forgotten, and the rest stay.
    let deleted = finished[3];
    store.delete(deleted).unwrap();
    let what = "the deleted scan forgotten";
    until_blocking(what, NET, || {
        (!watched.live.kept().contains(&deleted)).then_some(())
    })
    .unwrap();
    assert_eq!(watched.live.kept().len(), KEPT);
    let gone = watched.live.drawing(deleted).unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    assert_eq!(watched.trouble(), Vec::<String>::new());
    drop(writing);
}

#[test]
fn a_request_catches_a_scan_up_whatever_the_follower_has_come_to() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    // No follower: each request catches up with the store.
    let watched = Watched::new(store.clone());
    let synthetic = slide(3, 1, 0.0);
    let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    let none = watched.live.drawing(scan.id).unwrap_err();
    assert_eq!(none.kind(), ErrorKind::NotFound);
    assert!(none.message().contains("no frame drawn yet"), "{none}");
    let places: Vec<PointPx> = synthetic.frames.iter().map(|f| f.expected).collect();
    for k in 0..2 {
        scan.at(&synthetic.tiles[k], site(k as u32, k as u32, 0), places[k]);
    }
    assert!(
        watched.live.latest(scan.id).is_none(),
        "nothing draws it unasked"
    );
    let drawing = watched.live.drawing(scan.id).unwrap();
    assert_eq!(drawing.outline.frames, 2);
    assert_placed(&drawing, &[0, 1], &places[..2], TILE);
    scan.at(&synthetic.tiles[2], site(2, 2, 0), places[2]);
    let drawing = watched.live.drawing(scan.id).unwrap();
    assert_placed(&drawing, &[0, 1, 2], &places, TILE);
    // Finished, as the request finds it, and kept.
    scan.writer.finish().unwrap();
    assert!(watched.live.drawing(scan.id).unwrap().outline.finished);
    assert_eq!(watched.live.kept(), [scan.id]);

    // What isn't a scan being written, or among the last kept, has no mosaic.
    let project = store.ensure_project("Live").unwrap();
    let spec = DatasetSpec::new("snap", DatasetKind::Capture);
    let capture = store.begin(project.id, spec).unwrap();
    let refused = watched.live.drawing(capture.id()).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::NotFound);
    assert!(
        refused.message().contains("is a capture, not a scan"),
        "{refused}"
    );
    let nothing = watched.live.drawing(Id::new()).unwrap_err();
    assert_eq!(nothing.kind(), ErrorKind::NotFound);
    let mut old = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), json!({}));
    old.at(&synthetic.tiles[0], site(0, 0, 0), places[0]);
    old.writer.finish().unwrap();
    let old = watched.live.drawing(old.id).unwrap_err();
    assert!(old.message().contains("has finished"), "{old}");
}

#[test]
fn with_no_calibration_sets_a_scan_naming_one_is_developed_as_a_preview_is_and_says_so() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = Arc::new(MemoryStore::new(clock));
    let watched = Watched::new(store.clone());
    let tile = grey(TILE, 100);
    let named = json!({"calibration": {"set": 3, "version": 1}});
    let wrongly = json!({"calibration": "the third"});
    for metadata in [named, wrongly] {
        let mut scan = Scanning::begin(&*store, TILE, Some(mapping(0.0, false)), metadata);
        scan.at(&tile, site(0, 0, 0), PointPx::ORIGIN);
        let drawing = watched.live.drawing(scan.id).unwrap();
        assert_eq!(drawing.outline.tiles.len(), 1);
        assert_eq!(drawing.outline.calibration, None);
    }
    let notes = watched.notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("calibration set 3, but the host keeps no"),
        "{notes:?}"
    );
    let trouble = watched.trouble();
    assert_eq!(trouble.len(), 1, "{trouble:?}");
    assert!(
        trouble[0].contains("not a set and a version"),
        "{trouble:?}"
    );
}
