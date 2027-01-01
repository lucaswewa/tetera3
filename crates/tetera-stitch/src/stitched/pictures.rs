//! What a stitched image holds beside its tables, as `stitch` writes it, and as the kit's
//! seed writes a stitched image of its own (P4.04): the pyramid's artifact, in parts, and the
//! pictures made from the pyramid's overview.

use super::OVERVIEW;
use crate::dzi::{self, Pyramid};
use tetera_ext_api::core::Result;
use tetera_ext_api::data::{ArtifactKind, DatasetWriter, NewArtifact};

/// The JPEG quality of the thumbnail: a capture's (P1.24).
pub const THUMBNAIL_QUALITY: u8 = tetera_jpeg::Options::DEFAULT_QUALITY;

/// The pyramid's artifact, as a stitched image's is attached in parts:
/// [`dzi::ARTIFACT`], of kind `Pyramid`, its bytes the descriptor, each tile a part beside it.
pub fn pyramid_artifact() -> NewArtifact {
    NewArtifact {
        summary: "The mosaic as a deep-zoom pyramid: its descriptor, its tiles beside it."
            .to_owned(),
        ..NewArtifact::new(dzi::ARTIFACT, ArtifactKind::Pyramid, dzi::MEDIA_TYPE)
    }
}

/// The pictures of `pyramid`, attached to `writer` as a stitched image's are: its overview,
/// [`OVERVIEW`], the largest level at most [`dzi::OVERVIEW_SIDE`] pixels on its longer side,
/// as a JPEG at the pyramid's quality; and, if `thumbnail`, the dataset's thumbnail, the
/// overview at most [`dzi::THUMBNAIL_SIDE`] pixels on its longer side, at
/// [`THUMBNAIL_QUALITY`].
pub fn attach_pictures(
    writer: &mut dyn DatasetWriter,
    pyramid: &Pyramid,
    thumbnail: bool,
) -> Result<()> {
    let overview = NewArtifact {
        summary: format!(
            "The mosaic at most {} pixels on its longer side.",
            dzi::OVERVIEW_SIDE
        ),
        ..NewArtifact::new(OVERVIEW, ArtifactKind::Image, "image/jpeg")
    };
    writer.attach(overview, &dzi::jpeg(&pyramid.overview, dzi::QUALITY)?)?;
    if thumbnail {
        let small = dzi::jpeg(&dzi::thumbnail(&pyramid.overview)?, THUMBNAIL_QUALITY)?;
        writer.attach(NewArtifact::thumbnail_jpeg(), &small)?;
    }
    Ok(())
}
