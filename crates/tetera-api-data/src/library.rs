//! The library: the datasets the store holds, as the Gallery shows them, which the `gallery`
//! Thing and the routes share. Everything here blocks, as the store does: it is called off
//! the async threads.
//!
//! - **Card types.** A dataset is shown with the first registered type made for its
//!   workflow, else the first for its kind, else its kind's standard type ([`card_for`]).
//!   So the types the Gallery offers are each kind's standard type, unless a registered
//!   type shows every dataset of that kind, and every registered type.
//! - **A filter by card type** lists the datasets whose cards are of those types. When no
//!   other type can show a dataset of the kinds those types show, it is the store's own
//!   filter by kind, a page at a time; otherwise each dataset of those kinds is looked at,
//!   the newest first, as microscope's gallery looked at each of its items.
//! - **Deleting** goes on past a dataset that can't be deleted, which is kept, with why:
//!   one being written is busy. One gone already, as a result is with its source, counts as
//!   deleted.

use crate::entry::Entry;
use crate::gallery::{ArtifactLink, Deleted, Details, FrameView, Kept, ListData, Listed};
use crate::routes;
use std::collections::BTreeSet;
use std::sync::Arc;
use tetera_core::{Error, ErrorKind, Id, Result};
use tetera_data_api::name::same_name;
use tetera_data_api::store::MAX_PAGE;
use tetera_data_api::{
    Artifact, ArtifactKind, Card, CardType, Dataset, DatasetKind, DatasetReader, Query, Store,
    card_for,
};

/// The most frames `frames` gives at once.
pub const MAX_FRAMES: u32 = 1_000;

/// The datasets a store holds, shown with the card types registered.
pub(crate) struct Library {
    store: Arc<dyn Store>,
    /// The card types the extensions registered, by name.
    registered: Vec<CardType>,
}

/// The datasets a filter by card type lists.
#[derive(Debug, PartialEq)]
struct Filter {
    /// The card types' names.
    names: BTreeSet<String>,
    /// The kinds of dataset those types show.
    kinds: Vec<DatasetKind>,
    /// Whether every dataset of those kinds is shown with one of those types.
    exact: bool,
}

impl Library {
    /// The datasets `store` holds, shown with the card types `registered`, by name.
    pub(crate) fn new(store: Arc<dyn Store>, registered: Vec<CardType>) -> Self {
        Self { store, registered }
    }

    /// The store.
    pub(crate) fn store(&self) -> &Arc<dyn Store> {
        &self.store
    }

    /// Every card type a dataset may be shown with: each kind's standard type, in the kinds'
    /// order, or a registered type of the same name in its place, unless a registered type
    /// shows every dataset of that kind; then the other registered types, by name.
    pub(crate) fn card_types(&self) -> Vec<CardType> {
        let mut types = Vec::new();
        for kind in DatasetKind::ALL {
            let same = self.registered.iter().find(|t| t.name == kind.name());
            match same {
                Some(same) => types.push(same.clone()),
                None if self.falls_back(kind) => types.push(CardType::standard(kind)),
                None => {}
            }
        }
        let rest = (self.registered.iter())
            .filter(|t| !DatasetKind::ALL.iter().any(|k| k.name() == t.name));
        types.extend(rest.cloned());
        types
    }

    /// Whether a dataset of `kind` may be shown with its kind's standard type: unless a
    /// registered type, made for no workflow, shows every dataset of that kind.
    fn falls_back(&self, kind: DatasetKind) -> bool {
        !(self.registered.iter()).any(|t| t.workflow.is_none() && t.kinds.contains(&kind))
    }

    /// The names of the card types a dataset of `kind` may be shown with.
    fn possible(&self, kind: DatasetKind) -> impl Iterator<Item = &str> {
        let registered = (self.registered.iter())
            .filter(move |t| t.kinds.contains(&kind))
            .map(|t| t.name.as_str());
        registered.chain(self.falls_back(kind).then_some(kind.name()))
    }

    /// `dataset`'s card.
    pub(crate) fn card(&self, dataset: &Dataset) -> Card {
        card_for(&self.registered, dataset)
    }

    /// `dataset`'s entry.
    pub(crate) fn entry(&self, dataset: &Dataset) -> Entry {
        Entry::of(self.card(dataset), dataset)
    }

    /// The filter by the card types `names`: none if there are none, and
    /// [`ErrorKind::InvalidArgument`] if one isn't a card type's.
    fn filter(&self, names: &[String]) -> Result<Option<Filter>> {
        if names.is_empty() {
            return Ok(None);
        }
        let known = self.card_types();
        if let Some(unknown) = (names.iter()).find(|name| !known.iter().any(|t| &&t.name == name)) {
            let known: Vec<String> = known.iter().map(|t| format!("`{}`", t.name)).collect();
            return Err(Error::invalid_argument(format!(
                "there's no card type `{unknown}`: they are {}",
                known.join(", ")
            )));
        }
        let names: BTreeSet<String> = names.iter().cloned().collect();
        let kinds: Vec<DatasetKind> = (DatasetKind::ALL.into_iter())
            .filter(|&kind| self.possible(kind).any(|name| names.contains(name)))
            .collect();
        let exact =
            (kinds.iter()).all(|&kind| self.possible(kind).all(|name| names.contains(name)));
        Ok(Some(Filter {
            names,
            kinds,
            exact,
        }))
    }

    /// The page of entries `ask` asks for, the newest first: [`ErrorKind::InvalidArgument`]
    /// if its limit isn't 1 to [`MAX_PAGE`], or a card type it names isn't one.
    pub(crate) fn list(&self, ask: &ListData) -> Result<Listed> {
        let mut query = Query {
            project: None,
            kinds: Vec::new(),
            offset: ask.offset,
            limit: ask.limit,
        };
        query.check()?;
        match self.filter(&ask.card_types)? {
            None => self.page(&query),
            Some(filter) if filter.exact => {
                query.kinds = filter.kinds;
                self.page(&query)
            }
            Some(filter) => self.picked(&filter, ask.offset, ask.limit),
        }
    }

    /// The page of entries `query` asks the store for.
    fn page(&self, query: &Query) -> Result<Listed> {
        let page = self.store.list(query)?;
        Ok(Listed {
            entries: page.datasets.iter().map(|d| self.entry(d)).collect(),
            total: page.total,
            offset: page.offset,
        })
    }

    /// The page of `limit` entries from `offset` of the datasets `filter` lists, each looked
    /// at.
    fn picked(&self, filter: &Filter, offset: u64, limit: u32) -> Result<Listed> {
        let mut total = 0;
        let mut entries = Vec::new();
        self.scan(&filter.kinds, |dataset| {
            let card = self.card(dataset);
            if !filter.names.contains(&card.card_type) {
                return;
            }
            if total >= offset && entries.len() < limit as usize {
                entries.push(Entry::of(card, dataset));
            }
            total += 1;
        })?;
        Ok(Listed {
            entries,
            total,
            offset,
        })
    }

    /// Gives `each` every dataset of `kinds`, the newest first, a page of the store's at a
    /// time, and each once: a dataset begun meanwhile pushes those after it to the next page,
    /// where they are passed over. One deleted meanwhile may let one go unseen.
    fn scan(&self, kinds: &[DatasetKind], mut each: impl FnMut(&Dataset)) -> Result<()> {
        let mut offset = 0;
        let mut last: Option<Id<Dataset>> = None;
        loop {
            let query = Query {
                project: None,
                kinds: kinds.to_vec(),
                offset,
                limit: MAX_PAGE,
            };
            let page = self.store.list(&query)?;
            let got = page.datasets.len();
            for dataset in &page.datasets {
                if last.is_some_and(|last| dataset.id >= last) {
                    continue;
                }
                last = Some(dataset.id);
                each(dataset);
            }
            if got < MAX_PAGE as usize {
                return Ok(());
            }
            offset += got as u64;
        }
    }

    /// Deletes each of `datasets`, in order, once: those gone now, deleted now or before,
    /// and those kept, with why.
    pub(crate) fn delete(&self, datasets: &[Id<Dataset>]) -> Deleted {
        let mut done = Deleted::default();
        let mut asked = BTreeSet::new();
        for &id in datasets {
            if !asked.insert(id) {
                continue;
            }
            match self.store.delete(id) {
                Ok(()) => done.deleted.push(id),
                // Gone already: deleted with its source, if it is a result.
                Err(e) if e.kind() == ErrorKind::NotFound => done.deleted.push(id),
                Err(e) => {
                    if e.kind() != ErrorKind::Busy {
                        tracing::warn!("dataset {id} wasn't deleted: {e}");
                    }
                    let reason = format!("{}: {e}", e.kind().name());
                    done.kept.push(Kept {
                        dataset: id,
                        reason,
                    });
                }
            }
        }
        if !done.deleted.is_empty() {
            tracing::info!("{} datasets deleted", done.deleted.len());
        }
        done
    }

    /// Deletes every dataset shown with the card types `names`, the newest first: none if
    /// there are none, and [`ErrorKind::InvalidArgument`] if one isn't a card type's.
    pub(crate) fn delete_all(&self, names: &[String]) -> Result<Deleted> {
        let Some(filter) = self.filter(names)? else {
            return Ok(Deleted::default());
        };
        let mut ids = Vec::new();
        self.scan(&filter.kinds, |dataset| {
            if filter.exact || filter.names.contains(&self.card(dataset).card_type) {
                ids.push(dataset.id);
            }
        })?;
        Ok(self.delete(&ids))
    }

    /// Dataset `id`, to read: [`ErrorKind::NotFound`] if there is none.
    pub(crate) fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        self.store.read(id)
    }

    /// Dataset `id`'s details.
    pub(crate) fn details(&self, id: Id<Dataset>) -> Result<Details> {
        let reader = self.read(id)?;
        let dataset = reader.dataset().clone();
        let artifacts = (reader.artifacts()?.into_iter())
            .map(|artifact| ArtifactLink {
                href: routes::artifact(id, &artifact.name),
                artifact,
            })
            .collect();
        Ok(Details {
            entry: self.entry(&dataset),
            spec: reader.spec().clone(),
            dataset,
            artifacts,
        })
    }

    /// Dataset `id`'s frames from number `from`, at most `count` of them, each with where
    /// its pixels and its preview are: [`ErrorKind::InvalidArgument`] if `count` isn't 1 to
    /// [`MAX_FRAMES`].
    pub(crate) fn frames(&self, id: Id<Dataset>, from: u64, count: u32) -> Result<Vec<FrameView>> {
        if !(1..=MAX_FRAMES).contains(&count) {
            return Err(Error::invalid_argument(format!(
                "a page holds 1 to {MAX_FRAMES} frames, not {count}"
            )));
        }
        let reader = self.read(id)?;
        let artifacts = reader.artifacts()?;
        let frames = reader.frames(from, count as usize)?;
        let viewed = (frames.into_iter()).map(|frame| FrameView {
            raw: routes::frame(id, frame.index),
            preview: preview_of(&artifacts, reader.dataset(), frame.index)
                .map(|_| routes::preview(id, frame.index)),
            frame,
        });
        Ok(viewed.collect())
    }
}

/// The preview of frame `index` of `dataset`, among its `artifacts`: the one attached for
/// that frame, or, in a dataset of one frame, one attached for no frame in particular.
pub(crate) fn preview_of<'a>(
    artifacts: &'a [Artifact],
    dataset: &Dataset,
    index: u64,
) -> Option<&'a Artifact> {
    let previews = || (artifacts.iter()).filter(|a| a.kind == ArtifactKind::Preview);
    let own = previews().find(|a| a.frame == Some(index));
    let only = dataset.frames == 1 && index == 0;
    own.or_else(|| previews().find(|a| only && a.frame.is_none()))
}

/// The artifact among `artifacts` named `name`, whatever its case, as Windows names files.
pub(crate) fn named<'a>(artifacts: &'a [Artifact], name: &str) -> Option<&'a Artifact> {
    artifacts.iter().find(|a| same_name(&a.name, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_data_api::contract::{ORIGIN, frame, record, shape};
    use tetera_data_api::{DatasetSpec, FrameRecord, MemoryStore, NewArtifact, Place, Project};
    use tetera_ext_api::core::ManualClock;

    /// A store in memory, its clock at the contract's origin, and a project in it.
    fn store() -> (Arc<MemoryStore>, Id<Project>) {
        let store = Arc::new(MemoryStore::new(Arc::new(ManualClock::new(ORIGIN))));
        let project = store.ensure_project("Slides").unwrap();
        (store, project.id)
    }

    /// A finished dataset of `kind`, made by `workflow`, of `frames` frames: its ID.
    fn seed(
        store: &MemoryStore,
        project: Id<Project>,
        kind: DatasetKind,
        workflow: Option<&str>,
        frames: u32,
    ) -> Id<Dataset> {
        let mut spec = DatasetSpec::new(format!("A {}", kind.name()), kind).with_shape(shape());
        spec.workflow = workflow.map(str::to_owned);
        let mut writer = store.begin(project, spec).unwrap();
        for n in 0..frames {
            let place = match kind {
                DatasetKind::Burst => Place::burst(n),
                DatasetKind::Scan => Place::site(n),
                _ => Place::default(),
            };
            writer.write(&frame(shape(), n), record(place)).unwrap();
        }
        writer.finish().unwrap().id
    }

    /// A card type named `name`, for `kinds`, made for `workflow` if one is given.
    fn card_type(name: &str, kinds: &[DatasetKind], workflow: Option<&str>) -> CardType {
        let mut card_type = CardType::standard(kinds[0]);
        card_type.name = name.into();
        card_type.title = format!("Title of {name}");
        card_type.kinds = kinds.to_vec();
        card_type.workflow = workflow.map(str::to_owned);
        card_type
    }

    fn names(types: &[CardType]) -> Vec<&str> {
        types.iter().map(|t| t.name.as_str()).collect()
    }

    fn asked(card_types: &[&str], offset: u64, limit: u32) -> ListData {
        ListData {
            card_types: card_types.iter().map(|s| (*s).to_owned()).collect(),
            offset,
            limit,
        }
    }

    fn ids(listed: &Listed) -> Vec<Id<Dataset>> {
        listed.entries.iter().map(|e| e.card.dataset).collect()
    }

    #[test]
    fn the_card_types_are_the_kinds_standard_ones_and_those_registered() {
        let (store, _) = store();
        let none = Library::new(store.clone(), Vec::new());
        let standard = ["capture", "burst", "stack", "scan", "sequence", "result"];
        assert_eq!(names(&none.card_types()), standard);
        let registered = vec![
            // A workflow's scans, beside the other scans.
            card_type("example.spiral", &[DatasetKind::Scan], Some("spiral")),
            // Every capture and burst: their standard types are never shown.
            card_type("imaging", &[DatasetKind::Capture, DatasetKind::Burst], None),
            // A standard type's name: it takes that type's place.
            card_type("stack", &[DatasetKind::Stack], Some("focus")),
        ];
        let library = Library::new(store, registered);
        let types = library.card_types();
        let all = [
            "stack",
            "scan",
            "sequence",
            "result",
            "example.spiral",
            "imaging",
        ];
        assert_eq!(names(&types), all);
        assert_eq!(types[0].title, "Title of stack");
    }

    #[test]
    fn a_filter_is_the_stores_by_kind_when_no_other_type_shows_those_kinds() {
        let (store, _) = store();
        let registered = vec![
            card_type("example.spiral", &[DatasetKind::Scan], Some("spiral")),
            card_type("imaging", &[DatasetKind::Capture, DatasetKind::Burst], None),
        ];
        let library = Library::new(store, registered);
        let filter = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|s| (*s).to_owned()).collect();
            let got = library.filter(&names).unwrap().unwrap();
            (got.kinds, got.exact)
        };
        use DatasetKind::*;
        assert_eq!(filter(&["stack"]), (vec![Stack], true));
        assert_eq!(filter(&["imaging"]), (vec![Capture, Burst], true));
        // A workflow's scans are among the scans; the other scans are shown as scans.
        assert_eq!(filter(&["scan"]), (vec![Scan], false));
        assert_eq!(filter(&["example.spiral"]), (vec![Scan], false));
        assert_eq!(filter(&["scan", "example.spiral"]), (vec![Scan], true));
        assert_eq!(library.filter(&[]).unwrap(), None);
        // The standard types `imaging` shows every dataset of aren't offered.
        for unknown in ["capture", "burst", "Stack", "nothing"] {
            let refused = library.filter(&[unknown.to_owned()]).unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
            assert!(refused.to_string().contains(unknown), "{refused}");
        }
    }

    #[test]
    fn a_page_is_the_newest_first_filtered_by_card_type() {
        let (store, project) = store();
        let registered = vec![card_type(
            "example.spiral",
            &[DatasetKind::Scan],
            Some("spiral"),
        )];
        let library = Library::new(store.clone(), registered);
        let capture = seed(&store, project, DatasetKind::Capture, None, 1);
        let spiral = seed(&store, project, DatasetKind::Scan, Some("spiral"), 2);
        let scan = seed(&store, project, DatasetKind::Scan, None, 1);
        let other = seed(&store, project, DatasetKind::Scan, Some("raster"), 1);
        let spiral_2 = seed(&store, project, DatasetKind::Scan, Some("spiral"), 1);
        // Every one, then a page of them, by default.
        let all = library.list(&ListData::default()).unwrap();
        assert_eq!(ids(&all), [spiral_2, other, scan, spiral, capture]);
        assert_eq!((all.total, all.offset), (5, 0));
        let page = library.list(&asked(&[], 1, 2)).unwrap();
        assert_eq!(
            (ids(&page), page.total, page.offset),
            (vec![other, scan], 5, 1)
        );
        // The store's own filter, then each looked at.
        let captures = library.list(&asked(&["capture"], 0, 50)).unwrap();
        assert_eq!((ids(&captures), captures.total), (vec![capture], 1));
        let scans = library.list(&asked(&["scan"], 0, 50)).unwrap();
        assert_eq!((ids(&scans), scans.total), (vec![other, scan], 2));
        let spirals = library.list(&asked(&["example.spiral"], 1, 1)).unwrap();
        assert_eq!((ids(&spirals), spirals.total), (vec![spiral], 2));
        assert_eq!(spirals.entries[0].card.card_type, "example.spiral");
        let past = library.list(&asked(&["example.spiral"], 2, 1)).unwrap();
        assert_eq!((ids(&past), past.total), (vec![], 2));
        // A page of 1 to 500.
        for limit in [0, MAX_PAGE + 1] {
            let refused = library.list(&asked(&[], 0, limit)).unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
        }
    }

    #[test]
    fn a_dataset_is_looked_at_once_though_the_list_moves_between_pages() {
        let (store, project) = store();
        let registered = vec![card_type("example.spiral", &[DatasetKind::Scan], Some("s"))];
        let library = Library::new(store.clone(), registered);
        let count = MAX_PAGE as usize + 3;
        for _ in 0..count {
            seed(&store, project, DatasetKind::Scan, None, 1);
        }
        // A dataset begun as the first page is looked at pushes the list down by one.
        let mut seen = Vec::new();
        let mut begun = false;
        library
            .scan(&[DatasetKind::Scan], |dataset| {
                if !begun {
                    begun = true;
                    seed(&store, project, DatasetKind::Scan, None, 1);
                }
                seen.push(dataset.id);
            })
            .unwrap();
        let mut once = seen.clone();
        once.dedup();
        assert_eq!(
            seen.len(),
            count,
            "{} seen, {} of them once",
            seen.len(),
            once.len()
        );
        assert_eq!(once, seen);
        // Through a filter that looks at each, whatever its page.
        let scans = library
            .list(&asked(&["scan"], MAX_PAGE as u64, 10))
            .unwrap();
        assert_eq!((scans.entries.len(), scans.total), (4, count as u64 + 1));
    }

    #[test]
    fn deleting_keeps_what_is_being_written_and_counts_what_is_gone() {
        let (store, project) = store();
        let library = Library::new(store.clone(), Vec::new());
        let capture = seed(&store, project, DatasetKind::Capture, None, 1);
        let burst = seed(&store, project, DatasetKind::Burst, None, 2);
        let mut spec = DatasetSpec::new("Derived", DatasetKind::Result).with_shape(shape());
        spec.source = Some(burst);
        let mut writer = store.begin(project, spec).unwrap();
        writer
            .write(&frame(shape(), 0), FrameRecord::default())
            .unwrap();
        let result = writer.finish().unwrap().id;
        let spec = DatasetSpec::new("Growing", DatasetKind::Burst).with_shape(shape());
        let writing = store.begin(project, spec).unwrap();
        let growing = writing.id();
        let never = Id::new();
        // Its source deletes the result, which is then gone already; twice is once.
        let done = library.delete(&[burst, result, growing, never, burst]);
        assert_eq!(done.deleted, [burst, result, never]);
        assert_eq!(done.kept.len(), 1, "{:?}", done.kept);
        assert_eq!(done.kept[0].dataset, growing);
        assert!(done.kept[0].reason.starts_with("busy: "), "{:?}", done.kept);
        assert!(store.get(capture).is_ok() && store.get(growing).is_ok());
        // Every one of a card type, but what is being written.
        let refused = library.delete_all(&["nothing".into()]).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert_eq!(library.delete_all(&[]).unwrap(), Deleted::default());
        let done = library
            .delete_all(&["burst".into(), "capture".into()])
            .unwrap();
        assert_eq!(done.deleted, [capture]);
        assert_eq!(
            done.kept.iter().map(|k| k.dataset).collect::<Vec<_>>(),
            [growing]
        );
        drop(writing);
        let done = library.delete_all(&["burst".into()]).unwrap();
        assert_eq!((done.deleted, done.kept), (vec![growing], vec![]));
        assert_eq!(store.list(&Query::default()).unwrap().total, 0);
    }

    #[test]
    fn a_frame_has_its_own_preview_and_a_capture_one_for_none_in_particular() {
        let (store, project) = store();
        let library = Library::new(store.clone(), Vec::new());
        let preview = |name: &str, frame: Option<u64>| NewArtifact {
            frame,
            ..NewArtifact::new(name, ArtifactKind::Preview, "image/jpeg")
        };
        let spec = DatasetSpec::new("Burst", DatasetKind::Burst).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        for n in 0..3 {
            writer
                .write(&frame(shape(), n), record(Place::burst(n)))
                .unwrap();
        }
        writer.attach(preview("1.jpg", Some(1)), b"one").unwrap();
        writer.attach(preview("all.jpg", None), b"all").unwrap();
        let burst = writer.finish().unwrap().id;
        let frames = library.frames(burst, 0, 10).unwrap();
        let previews: Vec<Option<&str>> = frames.iter().map(|f| f.preview.as_deref()).collect();
        let one = format!("/api/v1/captures/{burst}/frames/1/preview");
        assert_eq!(previews, [None, Some(one.as_str()), None]);
        assert_eq!(frames[2].raw, format!("/api/v1/captures/{burst}/frames/2"));
        assert_eq!(library.frames(burst, 2, 1).unwrap()[0].frame.index, 2);
        for count in [0, MAX_FRAMES + 1] {
            let refused = library.frames(burst, 0, count).unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
        }
        // A capture's frame is shown with its preview for none in particular.
        let spec = DatasetSpec::new("Capture", DatasetKind::Capture).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        writer
            .write(&frame(shape(), 0), record(Place::default()))
            .unwrap();
        writer
            .attach(preview("preview.jpg", None), b"jpeg")
            .unwrap();
        let capture = writer.finish().unwrap().id;
        let frames = library.frames(capture, 0, 1).unwrap();
        assert!(frames[0].preview.is_some(), "{frames:?}");
        let details = library.details(capture).unwrap();
        assert_eq!(details.dataset.id, capture);
        let href = format!("/api/v1/captures/{capture}/artifacts/preview.jpg");
        assert_eq!(details.artifacts[0].href, href);
        let artifacts: Vec<Artifact> = details.artifacts.into_iter().map(|a| a.artifact).collect();
        assert_eq!(named(&artifacts, "PREVIEW.JPG").map(|a| a.bytes), Some(4));
        assert!(named(&artifacts, "../preview.jpg").is_none());
        let missing = library.details(Id::new()).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
    }
}
