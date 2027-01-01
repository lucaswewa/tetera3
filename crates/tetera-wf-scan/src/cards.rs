//! The card types of the scans' datasets: how the Gallery shows a scan. A card type names
//! the one workflow whose datasets it shows, so each of the four has its own, alike but for
//! its name, title and icon. Each opens frame by frame, counts the frames of those planned
//! and gives the time the scan took, downloads the whole as a ZIP, the log and the record,
//! and offers **Stitch**: the `stitch` Thing's `run`, given the dataset (P1.27).

use crate::log::SCAN_LOG;
use crate::record::SCAN_JSON;
use crate::{HISTO, POSITIONS, RASTER, SNAKE};
use tetera_ext_api::data::card::{CardAction, Download, Downloadable, Field, FieldValue, Viewer};
use tetera_ext_api::data::{CardType, DatasetKind};

/// The ID of the workflow that stitches a scan, and of its Thing (P4.04).
pub const STITCH: &str = "stitch";

/// Each scan workflow's card type: its name, its title and its icon, by the workflow's ID.
pub const CARDS: [(&str, &str, &str, &str); 4] = [
    (SNAKE, "tetera.snake_scan", "Snake scan", "grid_on"),
    (RASTER, "tetera.raster_scan", "Raster scan", "grid_view"),
    (
        POSITIONS,
        "tetera.positions_scan",
        "Scan of places",
        "place",
    ),
    (HISTO, "tetera.histo_scan", "Histo scan", "biotech"),
];

/// The four scans' card types.
pub fn card_types() -> Vec<CardType> {
    (CARDS.iter())
        .map(|&(workflow, name, title, icon)| card_type(workflow, name, title, icon))
        .collect()
}

/// What a scan's card offers to download, its primary first: the whole as a ZIP, then its
/// log, its record and its metadata.
pub fn downloads() -> Vec<Download> {
    vec![
        download("Everything (ZIP)", Downloadable::Archive, false),
        download(
            "Log",
            Downloadable::Artifact {
                name: SCAN_LOG.to_owned(),
            },
            true,
        ),
        download(
            "Record (JSON)",
            Downloadable::Artifact {
                name: SCAN_JSON.to_owned(),
            },
            true,
        ),
        download("Metadata (JSON)", Downloadable::Metadata, true),
    ]
}

/// The card type `name` of `workflow`'s scans.
fn card_type(workflow: &str, name: &str, title: &str, icon: &str) -> CardType {
    use FieldValue::*;
    CardType {
        name: name.to_owned(),
        title: title.to_owned(),
        icon: icon.to_owned(),
        kinds: vec![DatasetKind::Scan],
        workflow: Some(workflow.to_owned()),
        fields: [Frames, Size, Objective, PixelSize, Created, Duration]
            .iter()
            .map(Field::standard)
            .collect(),
        actions: vec![CardAction {
            label: "Stitch".to_owned(),
            thing: STITCH.to_owned(),
            action: "run".to_owned(),
            confirm: None,
            secondary: false,
        }],
        downloads: downloads(),
        viewer: Viewer::Frames,
    }
}

/// A download labelled `label`, of `file`.
fn download(label: &str, file: Downloadable, secondary: bool) -> Download {
    Download {
        label: label.to_owned(),
        file,
        secondary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Id, UtcTime};
    use tetera_ext_api::data::{Dataset, DatasetSpec, card_for};

    /// A scan, begun as `workflow` made it.
    fn scan(workflow: Option<&str>) -> Dataset {
        let mut spec = DatasetSpec::new("A scan", DatasetKind::Scan);
        spec.workflow = workflow.map(str::to_owned);
        Dataset::begun(Id::new(), Id::new(), &spec, UtcTime::UNIX_EPOCH)
    }

    #[test]
    fn each_card_type_passes_its_check_and_shows_its_workflows_scans_alone() {
        let types = card_types();
        assert_eq!(types.len(), 4);
        for card_type in &types {
            card_type.check().unwrap();
        }
        for (workflow, name, _, _) in CARDS {
            let card = card_for(&types, &scan(Some(workflow)));
            assert_eq!(card.card_type, name);
            assert_eq!(card.viewer, Viewer::Frames);
            assert_eq!(card.downloads, downloads());
            let stitch = &card.actions[0];
            assert_eq!(
                (stitch.thing.as_str(), stitch.action.as_str()),
                ("stitch", "run")
            );
        }
        // Another workflow's scan keeps the kind's standard card.
        let other = card_for(&types, &scan(Some("someone_elses_scan")));
        assert_eq!(other.card_type, "scan");
    }
}
