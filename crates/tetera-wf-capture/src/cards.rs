//! The card types of `capture`'s datasets: how the Gallery shows a capture and a burst.
//!
//! Each is for the datasets `capture` made alone, so it comes before its kind's standard
//! card ([`card_for`](tetera_ext_api::data::card_for)). A capture opens as its preview, and
//! downloads as that picture, its raw frame, or the whole; a burst opens frame by frame, and
//! downloads whole.

use crate::{ID, PREVIEW};
use tetera_ext_api::data::card::{Download, Downloadable, Field, FieldValue, Viewer};
use tetera_ext_api::data::{CardType, DatasetKind};

/// The name of a capture's card type.
pub const CAPTURE_CARD: &str = "tetera.capture";

/// The name of a burst's card type.
pub const BURST_CARD: &str = "tetera.burst";

/// A capture's card type and a burst's.
pub fn card_types() -> [CardType; 2] {
    [capture(), burst()]
}

/// What a capture's card offers to download, its primary first: the preview, the raw
/// frame, the whole as a ZIP, and the records.
pub fn capture_downloads() -> Vec<Download> {
    vec![
        download(
            "Picture (JPEG)",
            Downloadable::Artifact {
                name: PREVIEW.to_owned(),
            },
            false,
        ),
        download("Raw frame", Downloadable::Frame { index: 0 }, true),
        download("Everything (ZIP)", Downloadable::Archive, true),
        download("Metadata (JSON)", Downloadable::Metadata, true),
    ]
}

/// What a burst's card offers to download, its primary first: the whole as a ZIP, and the
/// records.
pub fn burst_downloads() -> Vec<Download> {
    vec![
        download("Everything (ZIP)", Downloadable::Archive, false),
        download("Metadata (JSON)", Downloadable::Metadata, true),
    ]
}

/// A capture's card type: where it was taken and how, opened as its preview.
fn capture() -> CardType {
    use FieldValue::*;
    CardType {
        name: CAPTURE_CARD.to_owned(),
        title: "Capture".to_owned(),
        icon: "photo_camera".to_owned(),
        kinds: vec![DatasetKind::Capture],
        workflow: Some(ID.to_owned()),
        fields: fields(&[
            Size, Position, Objective, Exposure, Gain, PixelSize, Created,
        ]),
        actions: Vec::new(),
        downloads: capture_downloads(),
        viewer: Viewer::Image {
            artifact: PREVIEW.to_owned(),
        },
    }
}

/// A burst's card type: its frames of those planned, how long it took, opened frame by
/// frame.
fn burst() -> CardType {
    use FieldValue::*;
    CardType {
        name: BURST_CARD.to_owned(),
        title: "Burst".to_owned(),
        icon: "burst_mode".to_owned(),
        kinds: vec![DatasetKind::Burst],
        workflow: Some(ID.to_owned()),
        fields: fields(&[Frames, Size, Position, Exposure, Created, Duration]),
        actions: Vec::new(),
        downloads: burst_downloads(),
        viewer: Viewer::Frames,
    }
}

/// The fields of `values`, each with its usual label.
fn fields(values: &[FieldValue]) -> Vec<Field> {
    values.iter().map(Field::standard).collect()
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
    fn both_card_types_pass_their_check_and_show_captures_datasets_alone() {
        let types = card_types();
        for card_type in &types {
            card_type.check().unwrap();
        }
        let capture = dataset(DatasetKind::Capture, Some(ID));
        let burst = dataset(DatasetKind::Burst, Some(ID));
        assert_eq!(card_for(&types, &capture).card_type, CAPTURE_CARD);
        assert_eq!(card_for(&types, &burst).card_type, BURST_CARD);
        // Another workflow's capture keeps its kind's standard card.
        let other = dataset(DatasetKind::Capture, Some("smart_scan"));
        assert_eq!(card_for(&types, &other).card_type, "capture");
        let card = card_for(&types, &capture);
        assert_eq!(
            card.viewer,
            Viewer::Image {
                artifact: "preview.jpg".to_owned()
            }
        );
        assert_eq!(card.downloads, capture_downloads());
        assert!(!card.downloads[0].secondary, "the picture first");
        assert_eq!(card_for(&types, &burst).viewer, Viewer::Frames);
    }
}
