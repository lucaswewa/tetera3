//! The card type of `sequence`'s datasets: how the Gallery shows a timelapse.
//!
//! It is for the datasets `sequence` made alone, so it comes before the standard sequence's
//! card ([`card_for`](tetera_ext_api::data::card_for)). A sequence opens frame by frame, with
//! the viewer's slider through them (P1.27), and downloads whole, or its record alone.

use crate::ID;
use crate::record::RECORD;
use tetera_ext_api::data::card::{Download, Downloadable, Field, FieldValue, Viewer};
use tetera_ext_api::data::{CardType, DatasetKind};

/// The name of a sequence's card type.
pub const SEQUENCE_CARD: &str = "tetera.sequence";

/// What a sequence's card offers to download, its primary first: the whole as a ZIP, its
/// record, and the records of its frames.
pub fn downloads() -> Vec<Download> {
    vec![
        download("Everything (ZIP)", Downloadable::Archive, false),
        download(
            "The sequence's record (JSON)",
            Downloadable::Artifact {
                name: RECORD.to_owned(),
            },
            true,
        ),
        download("Metadata (JSON)", Downloadable::Metadata, true),
    ]
}

/// A sequence's card type: its frames of its points, where and how they were taken, when it
/// started and how long it ran, opened frame by frame.
pub fn card_type() -> CardType {
    use FieldValue::*;
    CardType {
        name: SEQUENCE_CARD.to_owned(),
        title: "Sequence".to_owned(),
        icon: "timelapse".to_owned(),
        kinds: vec![DatasetKind::Sequence],
        workflow: Some(ID.to_owned()),
        fields: [
            Frames, Size, Position, Objective, Exposure, Created, Duration,
        ]
        .iter()
        .map(Field::standard)
        .collect(),
        actions: Vec::new(),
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

    /// A dataset of `kind`, begun as `workflow` made it.
    fn dataset(kind: DatasetKind, workflow: Option<&str>) -> Dataset {
        let mut spec = DatasetSpec::new("A dataset", kind);
        spec.workflow = workflow.map(str::to_owned);
        Dataset::begun(Id::new(), Id::new(), &spec, UtcTime::UNIX_EPOCH)
    }

    #[test]
    fn the_card_type_passes_its_check_and_shows_the_workflows_sequences_alone() {
        let types = [card_type()];
        types[0].check().unwrap();
        let sequence = dataset(DatasetKind::Sequence, Some(ID));
        let card = card_for(&types, &sequence);
        assert_eq!(card.card_type, SEQUENCE_CARD);
        assert_eq!(card.viewer, Viewer::Frames, "frame by frame, with a slider");
        assert_eq!(card.downloads, downloads());
        assert!(!card.downloads[0].secondary, "the ZIP first");
        // Another workflow's sequence keeps its kind's standard card.
        let other = dataset(DatasetKind::Sequence, Some("an_extensions_timelapse"));
        assert_eq!(card_for(&types, &other).card_type, "sequence");
        // And the workflow's card is for its sequences, not another kind it might write.
        let capture = dataset(DatasetKind::Capture, Some(ID));
        assert_eq!(card_for(&types, &capture).card_type, "capture");
    }
}
