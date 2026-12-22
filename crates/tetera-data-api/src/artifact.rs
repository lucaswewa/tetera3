//! Artifacts: files of known kinds kept with a dataset, such as its thumbnail, a capture's
//! preview JPEG, a stitched scan's deep-zoom image, a table of measurements, or a report.
//! The store keeps an artifact's bytes as they are given, with its kind and media type, and
//! its SHA-256 for provenance (M5).

use crate::dataset::Dataset;
use crate::name::check_file_name;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, Id, Result, UtcTime};

/// The longest summary, in characters.
pub const MAX_SUMMARY: usize = 1_000;

/// What an artifact is. More kinds may come, so a `match` on it needs a last arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ArtifactKind {
    /// The dataset's thumbnail, for its card: one at most.
    Thumbnail,
    /// A picture of a frame for people to look at, such as a capture's JPEG.
    Preview,
    /// An image made from the dataset.
    Image,
    /// An image in levels, for deep zoom.
    Pyramid,
    /// A volume of planes.
    Volume,
    /// A table.
    Table,
    /// Shapes on a frame.
    Annotations,
    /// A report, or a section of one.
    Report,
    /// Anything else.
    Other,
}

/// An artifact to attach.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NewArtifact {
    /// Its name, unique in its dataset: a file's name, such as `preview.jpg`.
    pub name: String,
    /// What it is.
    pub kind: ArtifactKind,
    /// Its media type, such as `image/jpeg`.
    pub media_type: String,
    /// The frame it is of, if it is of one: one written already.
    #[serde(default)]
    pub frame: Option<u64>,
    /// What it is, in a sentence.
    #[serde(default)]
    pub summary: String,
}

impl NewArtifact {
    /// An artifact named `name`, of `kind` and `media_type`, of no frame in particular.
    pub fn new(name: impl Into<String>, kind: ArtifactKind, media_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind,
            media_type: media_type.into(),
            frame: None,
            summary: String::new(),
        }
    }

    /// A JPEG thumbnail, `thumbnail.jpg`.
    pub fn thumbnail_jpeg() -> Self {
        Self::new("thumbnail.jpg", ArtifactKind::Thumbnail, "image/jpeg")
    }

    /// Whether it may be attached: its name a file's, its media type one, its summary short
    /// enough, and a thumbnail or a preview an image.
    pub fn check(&self) -> Result<()> {
        check_file_name("an artifact", &self.name)?;
        let token = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        };
        match self.media_type.split_once('/') {
            Some((top, sub)) if token(top) && token(sub) => {}
            _ => {
                return Err(Error::invalid_argument(format!(
                    "artifact {:?}'s media type, {:?}, isn't one such as image/jpeg",
                    self.name, self.media_type
                )));
            }
        }
        let picture = matches!(self.kind, ArtifactKind::Thumbnail | ArtifactKind::Preview);
        if picture && !self.media_type.starts_with("image/") {
            return Err(Error::invalid_argument(format!(
                "artifact {:?} is a picture, so its media type is an image's, not {:?}",
                self.name, self.media_type
            )));
        }
        if self.summary.chars().count() > MAX_SUMMARY {
            return Err(Error::invalid_argument(format!(
                "artifact {:?}'s summary is over {MAX_SUMMARY} characters",
                self.name
            )));
        }
        Ok(())
    }
}

/// An artifact, as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Artifact {
    /// Its ID.
    pub id: Id<Artifact>,
    /// The dataset it is kept with.
    pub dataset: Id<Dataset>,
    /// Its name.
    pub name: String,
    /// What it is.
    pub kind: ArtifactKind,
    /// Its media type.
    pub media_type: String,
    /// The frame it is of, if it is of one.
    #[serde(default)]
    pub frame: Option<u64>,
    /// What it is, in a sentence.
    #[serde(default)]
    pub summary: String,
    /// Its bytes.
    pub bytes: u64,
    /// Its SHA-256, in lower-case hexadecimal.
    pub sha256: String,
    /// When it was attached, by the store's clock.
    pub created: UtcTime,
}

impl Artifact {
    /// The record of `new`, whose bytes are `bytes`, attached to `dataset` at `created`.
    pub fn of(new: &NewArtifact, dataset: Id<Dataset>, bytes: &[u8], created: UtcTime) -> Self {
        Self {
            id: Id::new(),
            dataset,
            name: new.name.clone(),
            kind: new.kind,
            media_type: new.media_type.clone(),
            frame: new.frame,
            summary: new.summary.clone(),
            bytes: bytes.len() as u64,
            sha256: tetera_core::digest::hex(&tetera_core::digest::sha256(bytes)),
            created,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_artifact_is_checked_before_it_is_kept() {
        assert!(NewArtifact::thumbnail_jpeg().check().is_ok());
        let table = NewArtifact::new("nuclei.csv", ArtifactKind::Table, "text/csv");
        assert!(table.check().is_ok());
        let cases = [
            NewArtifact::new("a/b.jpg", ArtifactKind::Image, "image/jpeg"),
            NewArtifact::new("x.jpg", ArtifactKind::Image, "jpeg"),
            NewArtifact::new("x.jpg", ArtifactKind::Image, "image/ jpeg"),
            NewArtifact::new("thumb.csv", ArtifactKind::Thumbnail, "text/csv"),
            NewArtifact {
                summary: "x".repeat(MAX_SUMMARY + 1),
                ..table
            },
        ];
        for bad in cases {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn its_record_has_its_size_and_digest() {
        let at = UtcTime::from_unix_nanos(1_766_000_000_000_000_000);
        let artifact = Artifact::of(&NewArtifact::thumbnail_jpeg(), Id::new(), b"abc", at);
        assert_eq!(artifact.bytes, 3);
        assert!(
            artifact.sha256.starts_with("ba7816bf"),
            "{}",
            artifact.sha256
        );
        let json = serde_json::to_value(&artifact).unwrap();
        assert_eq!(json["kind"], "thumbnail");
        assert_eq!(serde_json::from_value::<Artifact>(json).unwrap(), artifact);
    }
}
