//! What changes in a store, told to each subscriber before the call that made the change
//! returns. A change says what to read again, not what that now is.

use crate::dataset::{Dataset, DatasetKind, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::Id;

/// What happened.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A project was made, or a dataset begun.
    Created,
    /// A frame was written to a dataset, or an artifact attached.
    Updated,
    /// A dataset was finished, or stopped: it is complete or incomplete now.
    Finished,
    /// A dataset was deleted.
    Deleted,
}

/// A change to what a store holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    /// What happened.
    pub what: What,
    /// The project it happened in.
    pub project: Id<Project>,
    /// The dataset it happened to, or none if it happened to the project.
    #[serde(default)]
    pub dataset: Option<Id<Dataset>>,
    /// The dataset's kind, so a filtered list can skip what it doesn't show.
    #[serde(default)]
    pub kind: Option<DatasetKind>,
}

impl Change {
    /// `what` happened to project `project`.
    pub fn of_project(what: What, project: Id<Project>) -> Self {
        Self {
            what,
            project,
            dataset: None,
            kind: None,
        }
    }

    /// `what` happened to `dataset`.
    pub fn of(what: What, dataset: &Dataset) -> Self {
        Self {
            what,
            project: dataset.project,
            dataset: Some(dataset.id),
            kind: Some(dataset.kind),
        }
    }
}
