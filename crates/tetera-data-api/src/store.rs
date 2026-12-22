//! The store's traits: [`Store`], which begins, lists, gets, reads and deletes datasets;
//! [`DatasetWriter`], which writes one; and [`DatasetReader`], which reads one back.
//!
//! The rules every store keeps, which [`contract`](crate::contract) checks:
//!
//! - **Times come from the store's clock.** A dataset's `created` and `finished`, a
//!   project's and an artifact's `created`, are its UTC when the call was made.
//! - **A dataset is listed from the moment it is begun,** writing, and stays listed until it
//!   is deleted. Lists are newest first, by ID.
//! - **A frame or an artifact that is refused changes nothing.**
//! - **A writer ends once:** finished, abandoned, or dropped. Dropped before it finishes, it
//!   leaves its dataset incomplete, with what was written. After it ends, it refuses
//!   everything.
//! - **A dataset being written can't be deleted:** that is refused as busy. Deleting a
//!   dataset deletes its results too.
//! - **A reader sees its dataset as it was when it was opened,** while it is written too.
//! - **Each change is told** to every subscriber, in order, before the call that made it
//!   returns, and nothing is told of what was refused.

use crate::artifact::{Artifact, NewArtifact};
use crate::change::Change;
use crate::dataset::{Dataset, DatasetKind, DatasetSpec, Project};
use crate::record::{FrameEntry, FrameRecord};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::Receiver;
use tetera_core::{Error, Frame, Id, Result};

/// The most datasets in one page.
pub const MAX_PAGE: u32 = 500;

/// Projects of datasets.
pub trait Store: Send + Sync {
    /// A new project named `name`: refused if the name isn't one
    /// ([`Project::check_name`]), or another project has it, whatever its case.
    fn create_project(&self, name: &str) -> Result<Project>;

    /// The project named `name`, whatever its case, made if there is none.
    fn ensure_project(&self, name: &str) -> Result<Project>;

    /// Every project, by name.
    fn projects(&self) -> Result<Vec<Project>>;

    /// Begins a dataset in `project`, as `spec` says: listed at once, being written. Refused
    /// if `spec` doesn't pass [`DatasetSpec::check`]; not found if the project, or a result's
    /// source, isn't there.
    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>>;

    /// A page of the datasets `query` asks for, the newest first.
    fn list(&self, query: &Query) -> Result<Page>;

    /// Dataset `id`, in whatever state it is.
    fn get(&self, id: Id<Dataset>) -> Result<Dataset>;

    /// Dataset `id`, to read back, as it is now.
    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>>;

    /// Deletes dataset `id`, its frames, its artifacts, and its results: refused as busy
    /// while it, or one of its results, is being written.
    fn delete(&self, id: Id<Dataset>) -> Result<()>;

    /// Every change from now.
    fn subscribe(&self) -> Receiver<Change>;
}

/// Writes one dataset. Dropped before it finishes, it leaves the dataset incomplete.
pub trait DatasetWriter: Send {
    /// The dataset's ID.
    fn id(&self) -> Id<Dataset>;

    /// The frames written so far.
    fn written(&self) -> u64;

    /// Writes `frame`, the next, with `record`: its number in the dataset. Refused if the
    /// frame isn't of the dataset's shape, if `record` doesn't pass [`FrameRecord::check`],
    /// if its place doesn't fit the dataset's kind ([`DatasetKind::check_place`]) or is
    /// another frame's, or if the dataset holds all the frames it may: as planned, or a
    /// capture's one.
    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64>;

    /// Attaches `artifact`, whose bytes are `bytes`. Refused if it doesn't pass
    /// [`NewArtifact::check`], if another artifact of the dataset has its name, whatever its
    /// case, if it is a second thumbnail, or if it is of a frame not yet written.
    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact>;

    /// Finishes the dataset: complete. Refused while it holds no frame and no artifact, and
    /// for a capture until its frame is written: abandon it instead.
    fn finish(&mut self) -> Result<Dataset>;

    /// Stops the dataset before it finishes, for `reason`: incomplete, with what was written.
    fn abandon(&mut self, reason: &str) -> Result<Dataset>;
}

/// Reads one dataset back, as it was when it was opened.
pub trait DatasetReader: Send {
    /// The dataset.
    fn dataset(&self) -> &Dataset;

    /// What it was begun with.
    fn spec(&self) -> &DatasetSpec;

    /// Its frames from number `from`, at most `count` of them; none past the last.
    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>>;

    /// Frame `index`'s pixels, packed as [`FrameShape::pack`](crate::FrameShape::pack) packs
    /// them.
    fn pixels(&self, index: u64) -> Result<Vec<u8>>;

    /// Its artifacts, in the order they were attached.
    fn artifacts(&self) -> Result<Vec<Artifact>>;

    /// Artifact `id`'s bytes.
    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>>;
}

/// Which datasets to list, and which page of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Query {
    /// Only this project's, if one is given.
    #[serde(default)]
    pub project: Option<Id<Project>>,
    /// Only these kinds; every kind if none is given.
    #[serde(default)]
    pub kinds: Vec<DatasetKind>,
    /// How many matching datasets to skip, the newest first.
    #[serde(default)]
    pub offset: u64,
    /// The most to give: 1 to [`MAX_PAGE`].
    pub limit: u32,
}

impl Default for Query {
    /// The first 50 datasets of every kind, in every project.
    fn default() -> Self {
        Self {
            project: None,
            kinds: Vec::new(),
            offset: 0,
            limit: 50,
        }
    }
}

impl Query {
    /// Whether it may be asked: its limit 1 to [`MAX_PAGE`].
    pub fn check(&self) -> Result<()> {
        if (1..=MAX_PAGE).contains(&self.limit) {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "a page holds 1 to {MAX_PAGE} datasets, not {}",
            self.limit
        )))
    }

    /// Whether `dataset` is one it asks for, its page aside.
    pub fn matches(&self, dataset: &Dataset) -> bool {
        self.project.is_none_or(|p| p == dataset.project)
            && (self.kinds.is_empty() || self.kinds.contains(&dataset.kind))
    }
}

/// A page of datasets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Page {
    /// The datasets, the newest first.
    pub datasets: Vec<Dataset>,
    /// How many datasets match, in every page.
    pub total: u64,
    /// How many matching datasets come before this page.
    pub offset: u64,
}
