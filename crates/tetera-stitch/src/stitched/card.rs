//! The card type of what `stitch` made: a stitched image, opened in deep zoom.

use super::{ID, OVERVIEW};
use crate::dzi;
use tetera_ext_api::data::card::{CardAction, Download, Downloadable, Field, FieldValue, Viewer};
use tetera_ext_api::data::{CardType, DatasetKind};

/// The name of a stitched image's card type.
pub const CARD: &str = "tetera.stitched";

/// A stitched image's card type: its pixels' size, when it was stitched, how long that took
/// and its bytes; opened in deep zoom, its descriptor the artifact [`dzi::ARTIFACT`] with its tiles
/// beside it (P4.11); its overview and the whole to download; and **Stitch again**, which
/// runs `stitch` given the dataset, whose scan it stitches again.
pub fn card_type() -> CardType {
    use FieldValue::*;
    CardType {
        name: CARD.to_owned(),
        title: "Stitched image".to_owned(),
        icon: "panorama".to_owned(),
        kinds: vec![DatasetKind::Result],
        workflow: Some(ID.to_owned()),
        fields: vec![
            Field::standard(&PixelSize),
            Field {
                label: "Stitched".to_owned(),
                value: Created,
            },
            Field::standard(&Duration),
            Field::standard(&Bytes),
        ],
        actions: vec![CardAction {
            label: "Stitch again".to_owned(),
            thing: ID.to_owned(),
            action: "run".to_owned(),
            confirm: None,
            secondary: true,
        }],
        downloads: vec![
            Download {
                label: "Overview (JPEG)".to_owned(),
                file: Downloadable::Artifact {
                    name: OVERVIEW.to_owned(),
                },
                secondary: false,
            },
            Download {
                label: "Everything (ZIP)".to_owned(),
                file: Downloadable::Archive,
                secondary: true,
            },
        ],
        viewer: Viewer::DeepZoom {
            artifact: dzi::ARTIFACT.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_passes_the_hosts_check_and_opens_the_pyramid() {
        let card = card_type();
        tetera_ext_api::cards::check(&card).unwrap();
        assert_eq!(
            card.viewer,
            Viewer::DeepZoom {
                artifact: "mosaic.dzi".into()
            }
        );
        assert_eq!(card.actions[0].thing, "stitch");
        assert_eq!(card.actions[0].action, "run");
    }
}
