//! A dataset as the Gallery lists it: its card, and where its files are ([`Entry`]).
//!
//! microscope's gallery gave each item's card with the paths of its files, so its app built
//! none; an entry does the same, with the data API's [`Card`] whole beside the paths, each
//! a path on the server under the API's prefix ([`routes`]).

use crate::routes;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::Id;
use tetera_data_api::card::{Downloadable, Viewer};
use tetera_data_api::{Card, Dataset};

/// A dataset, as the Gallery lists it: its card, and where its files are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// Its card, as its card type fills it in.
    pub card: Card,
    /// The frames it holds.
    pub frames: u64,
    /// The frames it was to hold, if that was said.
    #[serde(default)]
    pub planned: Option<u64>,
    /// Where its files are.
    pub links: Links,
}

/// Where a dataset's files are: each a path on the server, under the API's prefix, such as
/// `/api/v1/captures/{id}/zip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Links {
    /// Its thumbnail, if it has one.
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// Each of its card's downloads, in the card's order.
    pub downloads: Vec<String>,
    /// What its viewer opens: the picture, for an image or a deep zoom; for its frames, the
    /// path of a frame's preview, with `{index}` for the frame's number; none, if it has no
    /// viewer.
    #[serde(default)]
    pub viewer: Option<String>,
    /// Where it is deleted, with `DELETE`.
    pub delete: String,
}

impl Entry {
    /// `dataset`'s entry, shown with `card`.
    pub(crate) fn of(card: Card, dataset: &Dataset) -> Self {
        let id = dataset.id;
        let downloads = (card.downloads.iter())
            .map(|download| link(id, &download.file))
            .collect();
        let viewer = match &card.viewer {
            Viewer::None => None,
            Viewer::Image { artifact } | Viewer::DeepZoom { artifact } => {
                Some(routes::artifact(id, artifact))
            }
            Viewer::Frames => Some(routes::preview_template(id)),
        };
        let links = Links {
            thumbnail: card.thumbnail.map(|_| routes::thumbnail_of(id)),
            downloads,
            viewer,
            delete: routes::dataset(id),
        };
        Self {
            card,
            frames: dataset.frames,
            planned: dataset.planned,
            links,
        }
    }
}

/// Where dataset `id`'s `file` is downloaded from.
fn link(id: Id<Dataset>, file: &Downloadable) -> String {
    match file {
        Downloadable::Archive => routes::archive(id),
        Downloadable::Metadata => routes::metadata_of(id),
        Downloadable::Frame { index } => routes::frame(id, *index),
        Downloadable::Artifact { name } => routes::artifact(id, name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_data_api::card::Download;
    use tetera_data_api::contract::ORIGIN;
    use tetera_data_api::{CardType, DatasetKind, DatasetSpec};

    #[test]
    fn an_entry_says_where_each_of_its_files_is() {
        let id = "019b4a5e-0000-7000-8000-000000000001".parse().unwrap();
        let spec = DatasetSpec::new("Kidney", DatasetKind::Capture);
        let mut dataset = Dataset::begun(id, Id::new(), &spec, ORIGIN);
        dataset.frames = 1;
        dataset.thumbnail = Some(Id::new());
        let mut card_type = CardType::standard(DatasetKind::Capture);
        card_type.viewer = Viewer::Image {
            artifact: "preview 1.jpg".into(),
        };
        let downloads = [
            Downloadable::Metadata,
            Downloadable::Frame { index: 0 },
            Downloadable::Artifact {
                name: "Zellkern ä.csv".into(),
            },
        ];
        (card_type.downloads).extend(downloads.map(|file| Download {
            label: "One".into(),
            file,
            secondary: true,
        }));
        let entry = Entry::of(card_type.card(&dataset), &dataset);
        let at = format!("/api/v1/captures/{id}");
        assert_eq!(entry.links.delete, at);
        assert_eq!(entry.links.thumbnail, Some(format!("{at}/thumbnail")));
        assert_eq!(
            entry.links.downloads,
            [
                format!("{at}/zip"),
                format!("{at}/metadata"),
                format!("{at}/frames/0"),
                format!("{at}/artifacts/Zellkern%20%C3%A4.csv"),
            ]
        );
        let viewer = format!("{at}/artifacts/preview%201.jpg");
        assert_eq!(entry.links.viewer, Some(viewer));
        assert_eq!((entry.frames, entry.planned), (1, None));
        // Its frames, one at a time, and no thumbnail.
        dataset.thumbnail = None;
        let standard = CardType::standard(DatasetKind::Capture).card(&dataset);
        let entry = Entry::of(standard, &dataset);
        let preview = format!("{at}/frames/{{index}}/preview");
        assert_eq!(entry.links.viewer, Some(preview));
        assert_eq!(entry.links.thumbnail, None);
    }
}
