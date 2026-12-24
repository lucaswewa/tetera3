//! How the Gallery shows a spiral scan.

use crate::{CARD, ID};
use tetera_ext_api::data::card::{Download, Downloadable, Field, FieldValue, Viewer};
use tetera_ext_api::data::{CardType, DatasetKind};

/// The card type of the scans `spiral_scan` made, in place of a scan's standard card: its
/// frames of those planned, their size, the spiral's middle, the objective and pixel size,
/// when it was taken and how long it took. It opens frame by frame, and downloads whole or
/// as its records.
pub fn card_type() -> CardType {
    use FieldValue::*;
    let standard = |value: FieldValue| Field::standard(&value);
    CardType {
        name: CARD.to_owned(),
        title: "Spiral scan".to_owned(),
        icon: "grid_on".to_owned(),
        kinds: vec![DatasetKind::Scan],
        workflow: Some(ID.to_owned()),
        fields: vec![
            standard(Frames),
            standard(Size),
            // Its first frame's, which is the middle's.
            Field {
                label: "Centre".to_owned(),
                value: Position,
            },
            standard(Objective),
            standard(PixelSize),
            standard(Created),
            standard(Duration),
        ],
        actions: Vec::new(),
        downloads: vec![
            Download {
                label: "Everything (ZIP)".to_owned(),
                file: Downloadable::Archive,
                secondary: false,
            },
            Download {
                label: "Metadata (JSON)".to_owned(),
                file: Downloadable::Metadata,
                secondary: true,
            },
        ],
        viewer: Viewer::Frames,
    }
}
