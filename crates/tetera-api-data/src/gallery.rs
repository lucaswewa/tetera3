//! The `gallery` Thing (ADR-0021): microscope's `gallery` Thing, ported onto the data API's
//! store, with Tetera's `datasets` Thing's details, frames and changes.
//!
//! - **`card_types`:** the card types a dataset may be shown with, standard and registered.
//! - **`bulk_actions`:** what can be done with the datasets selected: deleting them.
//! - **`list_data`:** a page of the datasets, the newest first, filtered by card type, each
//!   an [`Entry`], with how many there are in every page.
//! - **`details` and `frames`:** a dataset, what it was begun with and its artifacts; its
//!   frames' records, a page at a time.
//! - **`delete_data` and `delete_all_data`:** the datasets selected, or every one of some
//!   card types; one being written is kept, with why.
//! - **`changed`:** every change to what the store holds, by whatever made it, to read the
//!   list again by.
//!
//! None of its actions takes the instrument lock: what they read and delete isn't the
//! instrument's, and the store itself refuses to delete a dataset being written.

use crate::entry::Entry;
use crate::library::{Library, MAX_FRAMES};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, DataProperty, Event, EventSpec, Prop, Thing, ThingCtx,
    ThingDefinition,
};
use tetera_api_core::error;
use tetera_api_core::forward::Forwarder;
use tetera_api_core::names;
use tetera_core::{Id, Result};
use tetera_data_api::store::MAX_PAGE;
use tetera_data_api::{Artifact, CardType, Change, Dataset, DatasetSpec, FrameEntry};

/// How long an invocation that only reads is kept once it ends: long enough to be read,
/// as the app reads it at once, and no longer, as a page is asked for at every change.
const READ_RETENTION: Duration = Duration::from_secs(60);

/// What `list_data` lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ListData {
    /// Only the datasets shown with these card types, by name; every dataset if none is
    /// given.
    pub card_types: Vec<String>,
    /// How many to pass over, the newest first.
    pub offset: u64,
    /// The most to give: 1 to 500.
    #[schemars(range(min = 1, max = 500))]
    pub limit: u32,
}

impl Default for ListData {
    /// The first 50 datasets, of every card type.
    fn default() -> Self {
        Self {
            card_types: Vec::new(),
            offset: 0,
            limit: 50,
        }
    }
}

/// A page of the datasets, as `list_data` gives it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Listed {
    /// The datasets' entries, the newest first.
    pub entries: Vec<Entry>,
    /// How many datasets are listed, in every page.
    pub total: u64,
    /// How many come before this page.
    pub offset: u64,
}

/// Which dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Which {
    /// The dataset's ID.
    pub dataset: Id<Dataset>,
}

/// Which frames of a dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FramesOf {
    /// The dataset's ID.
    pub dataset: Id<Dataset>,
    /// The first frame's number.
    #[serde(default)]
    pub from: u64,
    /// The most frames to give: 1 to 1,000.
    #[serde(default = "FramesOf::page")]
    #[schemars(range(min = 1, max = 1000))]
    pub count: u32,
}

impl FramesOf {
    /// The frames given when no count is: 100.
    fn page() -> u32 {
        100
    }
}

/// A frame of a dataset, with where its pixels and its preview are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameView {
    /// Its number, its own metadata, and its record.
    pub frame: FrameEntry,
    /// Where its raw pixels are.
    pub raw: String,
    /// Where its preview is, if it has one.
    #[serde(default)]
    pub preview: Option<String>,
}

/// A dataset, all of it but its frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Details {
    /// Its entry, as the Gallery lists it.
    pub entry: Entry,
    /// It, as the store has it.
    pub dataset: Dataset,
    /// What it was begun with.
    pub spec: DatasetSpec,
    /// Its artifacts, in the order they were attached, each with where it is.
    pub artifacts: Vec<ArtifactLink>,
}

/// An artifact of a dataset, with where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactLink {
    /// The artifact.
    pub artifact: Artifact,
    /// Where it is.
    pub href: String,
}

/// Which datasets to delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteData {
    /// Their IDs.
    pub datasets: Vec<Id<Dataset>>,
}

/// Which card types' datasets to delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteAllData {
    /// The card types, by name: none deletes nothing.
    pub card_types: Vec<String>,
}

/// What deleting did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Deleted {
    /// The datasets that are gone, deleted now or already, as a result is with its source.
    pub deleted: Vec<Id<Dataset>>,
    /// Those kept, with why.
    pub kept: Vec<Kept>,
}

/// A dataset that wasn't deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Kept {
    /// Its ID.
    pub dataset: Id<Dataset>,
    /// Why, led by its kind, as `busy: …` for one being written.
    pub reason: String,
}

/// What can be done with the datasets selected: an action of a Thing, invoked with their
/// IDs as its input's `datasets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BulkAction {
    /// What its button says.
    pub label: String,
    /// Its icon: a Material Symbol's name.
    pub icon: String,
    /// The Thing.
    pub thing: String,
    /// The Thing's action.
    pub action: String,
    /// A question to answer before it runs.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// The gallery, served as a Thing: see the module's description.
pub struct GalleryThing {
    library: Arc<Library>,
    card_types: Prop<Vec<CardType>>,
    bulk_actions: Prop<Vec<BulkAction>>,
    changed: Event<Change>,
    forwarder: Forwarder,
}

impl GalleryThing {
    /// The gallery of `library`.
    pub(crate) fn new(library: Arc<Library>) -> Self {
        let delete = BulkAction {
            label: "Delete".into(),
            icon: "delete".into(),
            thing: names::GALLERY.into(),
            action: "delete_data".into(),
            confirm: Some("Delete the datasets selected? They can't be got back.".into()),
        };
        Self {
            card_types: Prop::new(library.card_types()),
            bulk_actions: Prop::new(vec![delete]),
            changed: Event::new(),
            forwarder: Forwarder::new(),
            library,
        }
    }

    /// Whether it follows the store's changes, as `changed`: from when it starts until it
    /// stops.
    pub fn following(&self) -> bool {
        self.forwarder.is_running()
    }

    /// `work`, with its library, off the async threads, in `ctx`'s invocation: its error
    /// as an action's.
    async fn with<T: Send + 'static>(
        self: Arc<Self>,
        ctx: ActionCtx,
        work: impl FnOnce(&Library) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, ActionError> {
        let library = self.library.clone();
        ctx.blocking(move |_| work(&library))
            .await
            .map_err(error::action)
    }
}

impl Thing for GalleryThing {
    fn definition() -> ThingDefinition<Self> {
        let card_types = DataProperty::new(|t: &GalleryThing| &t.card_types)
            .read_only()
            .doc(
                "The card types a dataset may be shown with.\n\nEach kind's standard type, \
                 in the kinds' order, or a registered type of the same name in its place, \
                 unless a registered type shows every dataset of that kind; then the other \
                 types the extensions registered, by name. `list_data` filters by their \
                 names.",
            );
        let bulk_actions = DataProperty::new(|t: &GalleryThing| &t.bulk_actions)
            .read_only()
            .doc(
                "What can be done with the datasets selected.\n\nEach an action of a Thing, \
                 invoked with the datasets' IDs as its input's `datasets`: deleting them.",
            );
        let list_data = Action::new(|t: Arc<Self>, ctx, ask: ListData| {
            t.with(ctx, move |library| library.list(&ask))
        })
        .global_lock(false)
        .retention(READ_RETENTION)
        .doc(&format!(
            "Gives a page of the datasets, the newest first.\n\n`limit` of them, 1 to \
             {MAX_PAGE}, from `offset`, with how many there are; only those shown with \
             `card_types`, if any are given. Each comes with its card, and with where its \
             thumbnail, its downloads and its viewer's pictures are."
        ));
        let details = Action::new(|t: Arc<Self>, ctx, which: Which| {
            t.with(ctx, move |library| library.details(which.dataset))
        })
        .global_lock(false)
        .retention(READ_RETENTION)
        .doc(
            "Gives a dataset, all of it but its frames.\n\nIts entry, as `list_data` gives \
             it; the dataset as the store has it; what it was begun with; and its artifacts, \
             each with where it is.",
        );
        let frames = Action::new(|t: Arc<Self>, ctx, of: FramesOf| {
            t.with(ctx, move |library| {
                library.frames(of.dataset, of.from, of.count)
            })
        })
        .global_lock(false)
        .retention(READ_RETENTION)
        .doc(&format!(
            "Gives a dataset's frames.\n\n`count` of them, 1 to {MAX_FRAMES}, 100 if not \
             given, from number `from`; none past the last. Each with its metadata, its \
             record, and where its raw pixels and its preview are."
        ));
        let delete_data = Action::new(|t: Arc<Self>, ctx, which: DeleteData| {
            t.with(ctx, move |library| Ok(library.delete(&which.datasets)))
        })
        .global_lock(false)
        .doc(
            "Deletes the datasets given, with their frames, artifacts and results.\n\nOne \
             being written is kept, with why; one gone already is counted as deleted.",
        );
        let delete_all_data = Action::new(|t: Arc<Self>, ctx, which: DeleteAllData| {
            t.with(ctx, move |library| library.delete_all(&which.card_types))
        })
        .global_lock(false)
        .doc(
            "Deletes every dataset shown with the card types given.\n\nBy their names, as \
             `card_types` has them; none deletes nothing. One being written is kept, with \
             why.",
        );
        let changed = EventSpec::new(|t: &GalleryThing| &t.changed).doc(
            "What the store holds has changed.\n\nA project or a dataset made, a dataset \
             added to, finished or deleted, by whatever made the change: what to read again.",
        );
        ThingDefinition::new("Gallery")
            .description(
                "The datasets kept, as the Gallery shows them: their cards, a page at a \
                 time, filtered by card type; a dataset's details and frames; and deleting \
                 them. A dataset's files are at `/api/v1/captures/{id}`.",
            )
            .property("card_types", card_types)
            .property("bulk_actions", bulk_actions)
            .action("list_data", list_data)
            .action("details", details)
            .action("frames", frames)
            .action("delete_data", delete_data)
            .action("delete_all_data", delete_all_data)
            .event("changed", changed)
    }

    fn start(self: Arc<Self>, _ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let me = Arc::downgrade(&self);
        let told = self.library.store().subscribe();
        let started = self.forwarder.start("gallery", told, move |change| {
            let Some(me) = me.upgrade() else {
                return false;
            };
            me.changed.emit(change);
            true
        });
        async move { started.map_err(anyhow::Error::new) }
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.forwarder.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inputs_bounds_are_the_stores_and_the_librarys_and_their_defaults_within() {
        let list = serde_json::to_value(schemars::schema_for!(ListData)).unwrap();
        let limit = &list["properties"]["limit"];
        assert_eq!(limit["minimum"], 1);
        assert_eq!(limit["maximum"], MAX_PAGE);
        let frames = serde_json::to_value(schemars::schema_for!(FramesOf)).unwrap();
        let count = &frames["properties"]["count"];
        assert_eq!(count["minimum"], 1);
        assert_eq!(count["maximum"], MAX_FRAMES);
        assert!((1..=MAX_PAGE).contains(&ListData::default().limit));
        assert!((1..=MAX_FRAMES).contains(&FramesOf::page()));
        let asked: FramesOf = serde_json::from_value(serde_json::json!({
            "dataset": Id::<Dataset>::new(),
        }))
        .unwrap();
        assert_eq!((asked.from, asked.count), (0, 100));
    }
}
