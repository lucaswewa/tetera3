//! The workflow `stitch` (P4.04) in the test's own process: the simulator's scans, taken by
//! P4.03's bench and kept in the in-memory store as P4.00 keeps a scan, each stitched by a job
//! on an instrument of that store, as the server runs one.
//!
//! - A scan taken through its calibration set is stitched into a result of its own: its
//!   source the scan, its pyramid in parts, its overview, thumbnail and tables; each tile, as
//!   its table says, within a pixel of where the simulator's truth puts it.
//! - Given the stitched image, it stitches its scan again.
//! - Without correlation, each tile lies where the stage put it.
//! - What isn't a scan, and a run without one, are refused.
//! - A run that fails once its stitched image is begun leaves it incomplete, saying why, and
//!   without its pyramid, which leaves nothing unless it is whole.
//! - Deleting the scan deletes its stitched images.

mod bench;

use bench::{Bench, Grid, NET, Taken, off, scan};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, Error, Id, PointPx, Result, SystemClock};
use tetera_ext_api::data::{
    Artifact, ArtifactKind, Change, Dataset, DatasetKind, DatasetReader, DatasetSpec, DatasetState,
    DatasetWriter, FrameEntry, MemoryStore, NewArtifact, Page, Part, Parts, Project, Query, Store,
};
use tetera_ext_api::job::{FakeJobService, Job, JobService, JobState};
use tetera_ext_api::ui::{MemorySettings, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Instrument, Request, Workflow, submit};
use tetera_sim_camera::SimCameraSettings;
use tetera_stitch::dzi::{self, Geometry, OVERVIEW_SIDE, THUMBNAIL_SIDE};
use tetera_stitch::stitched::{self, PAIRS, Stitch, Stitched, TILES};
use tetera_store::calibration::{self, Calibrations};

/// An instrument of a scan's store, with `stitch` on it, and the jobs that run it.
struct Runner {
    store: Arc<MemoryStore>,
    jobs: FakeJobService,
    instrument: Instrument,
    project: Id<Project>,
}

impl Runner {
    /// `taken`'s store, `stitch` on it developing through `calibrations`, on `bench`'s clock.
    fn of(bench: &Bench, taken: Taken, calibrations: Arc<Calibrations>) -> Self {
        let store = Arc::new(taken.store);
        Self::on(bench, store.clone(), store, calibrations)
    }

    /// `taken`'s store, as [`Failing`] serves it to `stitch`.
    fn failing(bench: &Bench, taken: Taken, calibrations: Arc<Calibrations>) -> Self {
        let store = Arc::new(taken.store);
        let failing = Arc::new(Failing {
            inner: store.clone(),
            begun: Arc::new(AtomicBool::new(false)),
        });
        Self::on(bench, store, failing, calibrations)
    }

    /// `store`, served to `stitch` as `served`.
    fn on(
        bench: &Bench,
        store: Arc<MemoryStore>,
        served: Arc<dyn Store>,
        calibrations: Arc<Calibrations>,
    ) -> Self {
        let project = store
            .ensure_project("stitching")
            .expect("the scan's project")
            .id;
        let stitch: Arc<dyn Workflow> = Arc::new(Stitch::new(calibrations).expect("stitch"));
        tetera_ext_api::workflow::workflow::check(stitch.as_ref()).expect("it may register");
        let instrument = Instrument::new(
            served,
            Arc::new(MemorySettings::new()),
            Arc::new(vec![stitch]),
            Arc::new(MemoryLog::new()),
        );
        Self {
            store,
            jobs: FakeJobService::new(bench.shared.clone()),
            instrument,
            project,
        }
    }

    /// A run of `stitch` with `settings`, queued: refused as the host refuses one.
    fn submit(&self, settings: Value) -> Result<Job> {
        let Value::Object(settings) = settings else {
            panic!("settings are an object");
        };
        let request = Request::new(stitched::ID, self.project, "test").with_settings(settings);
        submit(&self.jobs, &self.instrument, request)
    }

    /// A run of `stitch` with `settings`, once it has ended.
    fn run(&self, settings: Value) -> Job {
        let job = self.submit(settings).expect("stitch queued");
        let (net, done) = (Cancel::new(), Cancel::new());
        let watchdog = std::thread::spawn({
            let (net, done) = (net.clone(), done.clone());
            move || {
                if SystemClock::new().wait_for(NET, &done).is_ok() {
                    net.cancel();
                }
            }
        });
        let ended = self.jobs.wait(job.id, Duration::MAX, &net);
        done.cancel();
        let _ = watchdog.join();
        ended.unwrap_or_else(|e| panic!("stitch didn't end in {NET:?}: {e}"))
    }

    /// A run of `stitch` with `settings` that ended well: what it gives back.
    fn stitched(&self, settings: Value) -> Stitched {
        let job = self.run(settings);
        assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
        let result = job.result.expect("its result");
        let made: Stitched = serde_json::from_value(result.output).expect("its output");
        assert_eq!(
            result.datasets,
            vec![made.dataset.uuid()],
            "the job's dataset"
        );
        made
    }

    fn read(&self, id: Id<Dataset>) -> Box<dyn DatasetReader> {
        self.store.read(id).expect("the dataset")
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

/// Why [`Failing`] refuses.
const REFUSAL: &str = "the store refuses, as the test has it";

/// The in-memory store, as a store that fails once the stitched image is begun: each frame's
/// pixels refused from then on, as the mosaic is drawn into its pyramid.
struct Failing {
    inner: Arc<MemoryStore>,
    begun: Arc<AtomicBool>,
}

impl Store for Failing {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.inner.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.inner.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.inner.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        let writer = self.inner.begin(project, spec)?;
        self.begun.store(true, Ordering::SeqCst);
        Ok(writer)
    }

    fn list(&self, query: &Query) -> Result<Page> {
        self.inner.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.inner.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        Ok(Box::new(Refusing {
            inner: self.inner.read(id)?,
            begun: self.begun.clone(),
        }))
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.inner.delete(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        self.inner.subscribe()
    }
}

/// A reader of [`Failing`]'s, refusing its frames' pixels once a dataset is begun.
struct Refusing {
    inner: Box<dyn DatasetReader>,
    begun: Arc<AtomicBool>,
}

impl DatasetReader for Refusing {
    fn dataset(&self) -> &Dataset {
        self.inner.dataset()
    }

    fn spec(&self) -> &DatasetSpec {
        self.inner.spec()
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        self.inner.frames(from, count)
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        if self.begun.load(Ordering::SeqCst) {
            return Err(Error::hardware(REFUSAL));
        }
        self.inner.pixels(index)
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        self.inner.artifacts()
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        self.inner.artifact_bytes(id)
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        self.inner.parts()
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        self.inner.artifact_parts(id, from, count)
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        self.inner.artifact_part(id, name)
    }
}

/// No calibration sets, in a folder of `name`'s.
///
/// `name` is its test's own, and not one given to the bench's `calibrated`, which names its
/// folders alike: each empties its folder first, and the tests run at once in one process.
fn no_sets(bench: &Bench, name: &str) -> Arc<Calibrations> {
    let folder = std::env::temp_dir().join(format!("tetera-stitch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    calibration::open(
        &folder,
        Arc::new(MemorySettings::new()),
        bench.shared.clone(),
    )
    .expect("the sets")
}

/// The table `name` of `reader`'s dataset: its header, and its rows, each cell by the
/// header's name.
fn table(reader: &dyn DatasetReader, name: &str) -> (String, Vec<Vec<(String, String)>>) {
    let artifacts = reader.artifacts().expect("its artifacts");
    let artifact = (artifacts.iter().find(|a| a.name == name)).unwrap_or_else(|| panic!("{name}"));
    assert_eq!(
        (artifact.kind, artifact.media_type.as_str()),
        (ArtifactKind::Table, "text/csv")
    );
    let text =
        String::from_utf8(reader.artifact_bytes(artifact.id).expect("its bytes")).expect("text");
    let mut lines = text.lines();
    let header = lines.next().expect("a header").to_owned();
    let names: Vec<String> = header.split(',').map(str::to_owned).collect();
    let rows = lines
        .map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            assert_eq!(cells.len(), names.len(), "{line}");
            (names.iter().cloned())
                .zip(cells.into_iter().map(str::to_owned))
                .collect()
        })
        .collect();
    (header, rows)
}

/// Cell `name` of `row`, as a number.
fn number(row: &[(String, String)], name: &str) -> f64 {
    let (_, cell) = row.iter().find(|(n, _)| n == name).expect(name);
    cell.parse()
        .unwrap_or_else(|e| panic!("{name}: {cell:?}: {e}"))
}

/// Cell `name` of `row`.
fn cell<'a>(row: &'a [(String, String)], name: &str) -> &'a str {
    &row.iter().find(|(n, _)| n == name).expect(name).1
}

/// The places the table of tiles gives, in its rows' order.
fn placed(rows: &[Vec<(String, String)>]) -> Vec<PointPx> {
    (rows.iter())
        .map(|row| PointPx::new(number(row, "x_px"), number(row, "y_px")))
        .collect()
}

#[test]
fn a_scan_is_stitched_into_a_result_of_its_own_each_tile_within_a_pixel_of_its_truth() {
    let bench = Bench::new(&SimCameraSettings::default());
    let (calibrations, named) = bench.calibrated("stitched-result", 4);
    let taken = scan(&bench, &Grid::default(), Some(named));
    let (scan_id, truth) = (taken.dataset, taken.truth.clone());
    let runner = Runner::of(&bench, taken, calibrations);
    let made = runner.stitched(json!({ "dataset": scan_id }));
    println!("{made:#?}");

    // What it says: 3 × 2 tiles, the 7 pairs along their sides used, through the scan's set.
    assert_eq!(
        (made.scan, made.tiles, made.correlation),
        (scan_id, 6, true)
    );
    assert_eq!((made.used, made.unsure, made.missed), (7, 0, 0));
    assert_eq!(made.calibration, Some(named));
    let geometry = Geometry::of(made.size).expect("its geometry");
    assert_eq!(
        (made.levels, made.pyramid_tiles),
        (geometry.levels(), geometry.count())
    );

    // A complete result of its own, whose source is the scan.
    let reader = runner.read(made.dataset);
    let dataset = reader.dataset();
    let scan = runner.read(scan_id);
    assert_eq!(dataset.kind, DatasetKind::Result);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!(dataset.name, "scan, stitched");
    assert_eq!(dataset.workflow.as_deref(), Some("stitch"));
    assert_eq!(reader.spec().source, Some(scan_id));
    assert_eq!(dataset.pixel_size, scan.dataset().pixel_size);
    assert_eq!(reader.spec().metadata["calibration"], json!(named));
    assert_eq!(reader.spec().metadata["size"], json!(made.size));

    // Its pyramid in parts, its overview, its thumbnail and its tables.
    let artifacts = reader.artifacts().expect("its artifacts");
    let mut names: Vec<&str> = artifacts.iter().map(|a| a.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "mosaic.dzi",
            "overview.jpg",
            "pairs.csv",
            "thumbnail.jpg",
            "tiles.csv"
        ]
    );
    let parts = reader.parts().expect("its parts");
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].artifact.name, dzi::ARTIFACT);
    assert_eq!(parts[0].artifact.kind, ArtifactKind::Pyramid);
    assert_eq!(
        (parts[0].folder.as_str(), parts[0].count),
        ("mosaic_files", geometry.count())
    );
    let descriptor = reader
        .artifact_bytes(parts[0].artifact.id)
        .expect("its descriptor");
    assert_eq!(descriptor, geometry.descriptor().into_bytes());
    let top = dzi::part("mosaic_files", geometry.top(), 0, 0);
    let first = reader
        .artifact_part(parts[0].artifact.id, &top)
        .expect("its first tile");
    let first = tetera_jpeg::decode(&first, 1 << 24).expect("a JPEG");
    assert_eq!((first.width(), first.height()), (255, 255));

    let jpeg = |name: &str| {
        let artifact = artifacts.iter().find(|a| a.name == name).expect(name);
        let bytes = reader.artifact_bytes(artifact.id).expect("its bytes");
        tetera_jpeg::decode(&bytes, 1 << 26).expect("a JPEG")
    };
    let overview = jpeg(stitched::OVERVIEW);
    let shown = geometry.size_at(geometry.fitting(OVERVIEW_SIDE));
    assert_eq!((overview.width(), overview.height()), shown);
    assert!(shown.0.max(shown.1) <= OVERVIEW_SIDE);
    let thumbnail = jpeg("thumbnail.jpg");
    assert_eq!(thumbnail.width().max(thumbnail.height()), THUMBNAIL_SIDE);
    assert!(dataset.thumbnail.is_some(), "the card's thumbnail");

    // The table of tiles: each where the simulator's truth puts it, within a pixel.
    let (_, tiles) = table(reader.as_ref(), TILES);
    assert_eq!(tiles.len(), 6);
    let off = off(&placed(&tiles), &truth);
    assert!(
        off.iter().all(|&o| o < 1.0),
        "each tile off its truth by {off:.3?}"
    );
    for (k, row) in tiles.iter().enumerate() {
        assert_eq!(number(row, "tile"), k as f64);
        assert_eq!(number(row, "site"), k as f64, "the sites' order");
        let from = [
            number(row, "from_stage_x_px"),
            number(row, "from_stage_y_px"),
        ];
        let by = [
            number(row, "x_px") - number(row, "stage_x_px"),
            number(row, "y_px") - number(row, "stage_y_px"),
        ];
        assert!((from[0] - by[0]).abs() < 2e-3 && (from[1] - by[1]).abs() < 2e-3);
    }
    // The table of pairs: each of the 7 used, missing by less than half a pixel.
    let (_, pairs) = table(reader.as_ref(), PAIRS);
    assert_eq!(pairs.len(), 7);
    for row in &pairs {
        assert_eq!(cell(row, "fate"), "used", "{row:?}");
        assert!(number(row, "miss_px") < 0.5, "{row:?}");
        assert!(number(row, "ratio") > 1.0, "{row:?}");
    }
}

#[test]
fn given_its_stitched_image_it_stitches_the_scan_again() {
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let scan_id = taken.dataset;
    let runner = Runner::of(&bench, taken, no_sets(&bench, "again"));
    let first = runner.stitched(json!({ "dataset": scan_id, "name": "First" }));
    let again = runner.stitched(json!({ "dataset": first.dataset }));
    assert_ne!(again.dataset, first.dataset);
    assert_eq!((again.scan, again.size), (scan_id, first.size));
    assert_eq!(runner.read(first.dataset).dataset().name, "First");
    let reader = runner.read(again.dataset);
    assert_eq!(
        reader.spec().source,
        Some(scan_id),
        "the scan's, not the first image's"
    );
    assert_eq!(reader.dataset().name, "scan, stitched");
    // The scan named no set: it says so, and develops as a capture's preview.
    assert_eq!(again.calibration, None);
    assert!(
        (again.developed.iter()).any(|s| s.contains("names no calibration set")),
        "{:?}",
        again.developed
    );
}

#[test]
fn without_correlation_each_tile_lies_where_the_stage_put_it() {
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let scan_id = taken.dataset;
    let runner = Runner::of(&bench, taken, no_sets(&bench, "stage"));
    let made = runner.stitched(json!({ "dataset": scan_id, "correlation": false }));
    assert!(!made.correlation);
    assert_eq!((made.used, made.unsure, made.missed), (0, 0, 0));
    let reader = runner.read(made.dataset);
    let (_, tiles) = table(reader.as_ref(), TILES);
    for row in &tiles {
        for axis in ["from_stage_x_px", "from_stage_y_px"] {
            assert!(number(row, axis).abs() < 2e-3, "{axis}: {row:?}");
        }
    }
    let (header, pairs) = table(reader.as_ref(), PAIRS);
    assert!(pairs.is_empty(), "no pair measured");
    assert_eq!(header, stitched::PAIRS_HEADER);
}

#[test]
fn what_isnt_a_scan_and_a_run_without_one_are_refused() {
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let scan_id = taken.dataset;
    let runner = Runner::of(&bench, taken, no_sets(&bench, "refused"));
    let refused = runner.submit(json!({})).expect_err("no scan");
    assert!(refused.message().contains("dataset:"), "{refused}");
    let refused = runner.submit(json!({ "dataset": scan_id, "scan": 1 }));
    assert!(refused.is_err(), "a setting it doesn't know");

    // A capture, and a result another workflow made of the scan.
    let store = runner.store.clone();
    let mut capture = (store.begin(
        runner.project,
        DatasetSpec::new("a capture", DatasetKind::Capture),
    ))
    .expect("a capture");
    let capture_id = capture.id();
    capture.abandon("a test's").expect("abandoned");
    let mut other = DatasetSpec::new("counted", DatasetKind::Result);
    other.source = Some(scan_id);
    other.workflow = Some("count_cells".to_owned());
    let mut result = store.begin(runner.project, other).expect("a result");
    let table = NewArtifact::new("cells.csv", ArtifactKind::Table, "text/csv");
    result.attach(table, b"x,y\n").expect("its table");
    let result_id = result.finish().expect("finished").id;
    for (id, said) in [(capture_id, "a capture"), (result_id, "a result")] {
        let job = runner.run(json!({ "dataset": id }));
        assert_eq!(job.state, JobState::Failed, "{said}");
        let error = job.error.expect("its error");
        assert!(
            error.message.contains("not a scan"),
            "{said}: {}",
            error.message
        );
    }
    // A dataset that isn't there.
    let job = runner.run(json!({ "dataset": Id::<Dataset>::new() }));
    assert_eq!(job.state, JobState::Failed);
}

#[test]
fn a_run_that_fails_once_its_image_is_begun_leaves_it_incomplete_without_its_pyramid() {
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let scan_id = taken.dataset;
    let runner = Runner::failing(&bench, taken, no_sets(&bench, "failing"));
    let job = runner.run(json!({ "dataset": scan_id }));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.expect("its error");
    assert!(error.message.contains(REFUSAL), "{}", error.message);
    // The stitched image it began is kept, incomplete, saying why; its pyramid left nothing,
    // and nothing was attached after it.
    let results = Query {
        kinds: vec![DatasetKind::Result],
        ..Query::default()
    };
    let page = runner.store.list(&results).expect("the results");
    let [image] = &page.datasets[..] else {
        panic!("one result, not {:?}", page.datasets)
    };
    assert_eq!(image.state, DatasetState::Incomplete);
    let reason = image.reason.as_deref().unwrap_or_default();
    assert!(reason.contains(REFUSAL), "{reason:?}");
    let reader = runner.read(image.id);
    let (artifacts, parts) = (reader.artifacts().expect("its artifacts"), reader.parts());
    assert!(artifacts.is_empty(), "{artifacts:?}");
    assert!(parts.expect("its parts").is_empty());
    // The scan is as it was.
    assert_eq!(runner.read(scan_id).dataset().state, DatasetState::Complete);
}

#[test]
fn deleting_the_scan_deletes_its_stitched_images() {
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let scan_id = taken.dataset;
    let runner = Runner::of(&bench, taken, no_sets(&bench, "deleted"));
    let first = runner.stitched(json!({ "dataset": scan_id }));
    let again = runner.stitched(json!({ "dataset": first.dataset }));
    runner.store.delete(scan_id).expect("the scan deleted");
    for id in [scan_id, first.dataset, again.dataset] {
        assert!(runner.store.read(id).is_err(), "{id} is gone");
    }
}

#[test]
fn stitch_holds_no_lock_and_is_a_process() {
    let bench = Bench::new(&SimCameraSettings::default());
    let stitch = Stitch::new(no_sets(&bench, "descriptor")).expect("stitch");
    let descriptor = stitch.descriptor();
    assert_eq!(descriptor.id, "stitch");
    assert_eq!(
        descriptor.category,
        tetera_ext_api::workflow::Category::Process
    );
    assert_eq!(descriptor.lock, tetera_ext_api::job::LockUse::OptOut);
    let defaults: &Values = &stitch.settings().schema().defaults;
    assert_eq!(defaults.get("correlation"), Some(&json!(true)));
}
