//! What the spiral scan's tests share: the sample installed as the server installs it, a
//! run's output, what the store holds of a scan, and where the spiral's points are.

#![allow(dead_code)]

use ext_spiral_scan::{SpiralOutput, spiral};
use std::time::Duration;
use tetera_ext_api::core::{Id, StagePos, Um};
use tetera_ext_api::data::{Dataset, DatasetSpec, FrameEntry, Store};
use tetera_ext_api::job::Job;
use tetera_ext_api::prelude::*;
use tetera_ext_api::serde_json::{self, Value};
use tetera_ext_api::ui::Values;

/// The extension, as the server installs it (ADR-0015).
pub const EXTENSION: &str = "org.tetera.samples.spiral-scan";

/// How long a test waits for a thread, a frame or a job, in real time, before it fails:
/// long, for a machine that builds while it tests. A safety net, never a measure.
pub const SAFETY: Duration = Duration::from_secs(120);

/// A registrar with the sample installed, as the server installs it.
pub fn installed() -> Registrar {
    let mut registrar = Registrar::new();
    let about = About::new(
        EXTENSION,
        "Spiral scan, a sample workflow",
        Version::new(0, 1, 0),
    );
    let sample = extension::from_fn(about, ext_spiral_scan::register);
    registrar.install(&sample).unwrap();
    registrar
}

/// `json`, an object, as settings.
pub fn values(json: Value) -> Values {
    match json {
        Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// A run's output, as its job left it.
pub fn output(job: &Job) -> SpiralOutput {
    let result = job.result.as_ref().expect("a result");
    serde_json::from_value(result.output.clone()).expect("a spiral scan's output")
}

/// The one dataset job `job` recorded, which a failed or cancelled job keeps too.
pub fn its_dataset(job: &Job) -> Id<Dataset> {
    let result = job.result.as_ref().expect("the job keeps what it recorded");
    let [dataset] = result.datasets.as_slice() else {
        panic!("{:?}", result.datasets)
    };
    Id::from_uuid(*dataset)
}

/// What `store` holds of `dataset`: the dataset, how it was begun, and its frames.
pub fn read(store: &dyn Store, dataset: Id<Dataset>) -> (Dataset, DatasetSpec, Vec<FrameEntry>) {
    let reader = store.read(dataset).unwrap();
    let frames = reader.frames(0, 10_000).unwrap();
    (reader.dataset().clone(), reader.spec().clone(), frames)
}

/// The spiral's points about `centre`, `spacing` apart, the first `n`.
pub fn points(centre: StagePos, spacing: f64, n: usize) -> Vec<StagePos> {
    (spiral(spacing).take(n))
        .map(|[x, y]| StagePos::new(centre.x + Um(x), centre.y + Um(y), centre.z))
        .collect()
}
