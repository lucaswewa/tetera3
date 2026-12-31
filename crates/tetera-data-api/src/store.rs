//! The store's traits: [`Store`], which begins, lists, gets, reads and deletes datasets;
//! [`DatasetWriter`], which writes one; [`PartsWriter`], which writes one artifact of it in
//! parts (since 1.1.0, ADR-0047); and [`DatasetReader`], which reads one back.
//!
//! The rules every store keeps, which [`contract`](crate::contract) checks:
//!
//! - **Times come from the store's clock.** A dataset's `created` and `finished`, a
//!   project's and an artifact's `created`, are its UTC when the call was made: an artifact
//!   in parts', when it finishes.
//! - **A dataset is listed from the moment it is begun,** writing, and stays listed until it
//!   is deleted. Lists are newest first, by ID.
//! - **A frame, an artifact or a part that is refused changes nothing.**
//! - **A writer ends once:** finished, abandoned, or dropped. Dropped before it finishes, it
//!   leaves its dataset incomplete, with what was written. After it ends, it refuses
//!   everything.
//! - **An artifact in parts is kept once it finishes, and whole,** or not at all: abandoned,
//!   or dropped, or its dataset's writer ending first, it leaves nothing. Its parts tell no
//!   change; its finish tells one.
//! - **A dataset being written can't be deleted:** that is refused as busy. Deleting a
//!   dataset deletes its results too.
//! - **A reader sees its dataset as it was when it was opened,** while it is written too.
//! - **Each change is told** to every subscriber, in order, before the call that made it
//!   returns, and nothing is told of what was refused.

use crate::artifact::{Artifact, NewArtifact};
use crate::change::Change;
use crate::dataset::{Dataset, DatasetKind, DatasetSpec, Project};
use crate::parts::{Part, Parts};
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
    /// case, or an artifact in parts has it as its folder, if it is a second thumbnail, or if
    /// it is of a frame not yet written.
    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact>;

    /// Finishes the dataset: complete. Refused while it holds no frame and no artifact, and
    /// for a capture until its frame is written: abandon it instead. Refused too while an
    /// artifact of it is being written in parts: finish or abandon that first.
    fn finish(&mut self) -> Result<Dataset>;

    /// Stops the dataset before it finishes, for `reason`: incomplete, with what was written.
    /// An artifact of it being written in parts is abandoned.
    fn abandon(&mut self, reason: &str) -> Result<Dataset>;

    /// Begins `artifact` in parts (since 1.1.0, ADR-0047): the writer of its parts, which
    /// doesn't borrow this one, so the dataset's own writes go on meanwhile. It is checked as
    /// [`attach`](Self::attach) checks one, and its name is the dataset's from now on. It can't
    /// be a thumbnail, which is attached whole.
    ///
    /// By default it is refused, as by a store that keeps no artifact in parts.
    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        Err(Error::invalid_argument(format!(
            "dataset {}'s store keeps no artifact in parts: attach {:?} whole",
            self.id(),
            artifact.name
        )))
    }
}

/// Writes one artifact of a dataset in parts (since 1.1.0, ADR-0047), which
/// [`DatasetWriter::attach_parts`] begins, a part at a time; then finishes it, or abandons it.
///
/// Its parts are in a folder of its own, each named by a path in it, such as
/// `mosaic_files/12/3_4.jpeg` ([`name::check_part_name`](crate::name::check_part_name)). The
/// folder is the first file name of its first part. It ends once: finished, abandoned, or
/// dropped, when it leaves nothing. After it ends, or once its dataset's writer has, it
/// refuses everything.
pub trait PartsWriter: Send {
    /// The parts written so far.
    fn written(&self) -> u64;

    /// Writes part `name`, whose bytes are `bytes`. It tells no change. Refused if `name`
    /// isn't a part's ([`check_part_name`](crate::name::check_part_name)), or isn't in the
    /// folder the first part names; if a part of it has the name, or has it as a folder, or
    /// it is below another part, whatever its case; and for a first part whose folder is an
    /// artifact's name, its own artifact's included, or another artifact's folder.
    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()>;

    /// Finishes the artifact, whose own bytes are `bytes`, such as a deep-zoom pyramid's
    /// descriptor: its record, with its parts', as the dataset keeps it from now on, and one
    /// change told, as an artifact attached whole tells one. Refused while it has no part.
    fn finish(&mut self, bytes: &[u8]) -> Result<Parts>;

    /// Abandons the artifact: nothing of it is kept, and its names are free again.
    fn abandon(&mut self) -> Result<()>;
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

    /// Its artifacts, in the order they were attached: an artifact in parts, when it
    /// finished.
    fn artifacts(&self) -> Result<Vec<Artifact>>;

    /// Artifact `id`'s bytes: an artifact in parts', its own.
    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>>;

    /// Its artifacts in parts (since 1.1.0, ADR-0047), in the order they finished, each with
    /// its parts' folder, count and bytes.
    ///
    /// By default none, as a store that keeps no artifact in parts holds none.
    fn parts(&self) -> Result<Vec<Parts>> {
        Ok(Vec::new())
    }

    /// Artifact `id`'s parts (since 1.1.0), in the order they were written, from part number
    /// `from`, at most `count` of them: none past the last, and none for an artifact attached
    /// whole. Not found if the dataset has no artifact `id`.
    ///
    /// By default none, as a store that keeps no artifact in parts holds none.
    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        let _ = (from, count);
        if self.artifacts()?.iter().any(|a| a.id == id) {
            return Ok(Vec::new());
        }
        Err(Error::not_found(format!(
            "dataset {} has no artifact {id}",
            self.dataset().id
        )))
    }

    /// Part `name` of artifact `id` (since 1.1.0): its bytes, found by its name, whatever its
    /// case, without reading every part's record. Not found if the artifact has no such part,
    /// as an artifact attached whole has none, and a name that isn't a part's names none.
    ///
    /// By default not found, as a store that keeps no artifact in parts holds none.
    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        Err(Error::not_found(format!(
            "dataset {}'s store keeps no artifact in parts: artifact {id} has no part {name:?}",
            self.dataset().id
        )))
    }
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
