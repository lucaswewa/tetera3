//! Artifacts in parts (ADR-0047), since the extension API's 1.1.0: one too large to hand over
//! as one buffer, such as a deep-zoom pyramid's thousands of tiles, written a part at a time
//! by a [`PartsWriter`](crate::PartsWriter) and read a part at a time.
//!
//! - **Its parts are in a folder of its own,** each named by a path in it, such as
//!   `mosaic_files/12/3_4.jpeg` ([`check_part_name`]). The folder is the first file name of
//!   its first part, and every later part is in it.
//! - **A name is the dataset's once,** as Windows compares names: a folder is no artifact's
//!   name nor another artifact's folder, and a part is not written twice, nor is it another
//!   part's folder. [`PartNames`] keeps an artifact's own, for a store to refuse one twice.
//! - **Its records:** [`Parts`], the artifact with its folder and its parts' count and bytes,
//!   and [`Part`], a part's name and bytes.

use crate::artifact::Artifact;
use crate::name::{check_part_name, folded, same_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tetera_core::{Error, Result};

/// An artifact in parts, as the store keeps it: the artifact, the folder its parts are in, and
/// their count and bytes. The artifact's own `bytes` and `sha256` are its own bytes', as a
/// deep-zoom pyramid's descriptor's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Parts {
    /// The artifact.
    pub artifact: Artifact,
    /// The folder its parts are in, each part's first file name, such as `mosaic_files`.
    pub folder: String,
    /// How many parts it has.
    pub count: u64,
    /// Their bytes, all told.
    pub bytes: u64,
}

impl Parts {
    /// The record of `artifact`'s parts: `count` of them in `folder`, of `bytes` bytes.
    pub fn new(artifact: Artifact, folder: impl Into<String>, count: u64, bytes: u64) -> Self {
        Self {
            artifact,
            folder: folder.into(),
            count,
            bytes,
        }
    }
}

/// One part of an artifact: its name, a path in its artifact's folder, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Part {
    /// Its name, such as `mosaic_files/12/3_4.jpeg`.
    pub name: String,
    /// Its bytes.
    pub bytes: u64,
}

impl Part {
    /// Part `name`, of `bytes` bytes.
    pub fn new(name: impl Into<String>, bytes: u64) -> Self {
        Self {
            name: name.into(),
            bytes,
        }
    }
}

/// The names of one artifact's parts as they are written, for a store to refuse one that
/// can't be the next (ADR-0047): each name checked, in the artifact's folder, each folder
/// spelled as the parts before it spelled it, and neither another part's name nor a folder of
/// other parts, nor below another part, as Windows compares names.
///
/// Whether the folder is the dataset's to take, being no artifact's name and no other
/// artifact's folder, is the store's to check, as it alone knows the dataset's names.
///
/// ```
/// use tetera_data_api::parts::PartNames;
///
/// let mut names = PartNames::new();
/// names.take("mosaic_files/0/0_0.jpeg")?;
/// assert_eq!(names.folder(), Some("mosaic_files"));
/// assert!(names.check("mosaic_files/0/0_0.JPEG").is_err(), "written");
/// assert!(names.check("tiles/0/0_0.jpeg").is_err(), "in another folder");
/// assert!(names.check("MOSAIC_FILES/1/0_0.jpeg").is_err(), "its folder spelled otherwise");
/// assert!(names.check("mosaic_files/0").is_err(), "a folder of parts");
/// assert!(names.check("mosaic_files/0/0_0.jpeg/x").is_err(), "below a part");
/// names.check("mosaic_files/1/0_0.jpeg")?;
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct PartNames {
    /// The artifact's folder, as its first part names it.
    folder: Option<String>,
    /// Each part's name, folded.
    parts: HashSet<String>,
    /// Each folder that holds a part, the artifact's and those below it: folded, and as the
    /// first part in it spelled it.
    folders: HashMap<String, String>,
}

impl PartNames {
    /// The names of an artifact with no parts yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The artifact's folder: its first part's first file name, once a part is taken.
    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    /// How many parts are taken.
    pub fn len(&self) -> usize {
        self.parts.len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Whether `name` may be the artifact's next part's: refused, saying why, if it isn't a
    /// part's name ([`check_part_name`]); if it is in another folder than the first part's;
    /// if one of its folders is spelled otherwise than the parts before it spelled it, as a
    /// ZIP's paths and a viewer's addresses are compared exactly; if a part has it, or if it
    /// is a folder of parts, or below a part, as Windows compares names.
    pub fn check(&self, name: &str) -> Result<()> {
        check_part_name(name)?;
        let refuse = |why: String| Err(Error::invalid_argument(format!("part {name:?} {why}")));
        let (folder, _) = name.split_once('/').unwrap_or((name, ""));
        if let Some(own) = &self.folder
            && !same_name(own, folder)
        {
            return refuse(format!(
                "isn't in its artifact's folder, `{own}`: every part of an artifact is in the \
                 folder its first part names"
            ));
        }
        for above in folders(name) {
            if let Some(spelled) = self.folders.get(&folded(above))
                && spelled != above
            {
                return refuse(format!(
                    "is in folder `{above}`, which the parts before it spell `{spelled}`: \
                     spell each folder as they do"
                ));
            }
        }
        let key = folded(name);
        if self.parts.contains(&key) {
            return refuse("is written already, whatever its case".into());
        }
        if self.folders.contains_key(&key) {
            return refuse("is a folder of other parts".into());
        }
        if folders(name).any(|above| self.parts.contains(&folded(above))) {
            return refuse("is below another part, which is a file".into());
        }
        Ok(())
    }

    /// Takes `name` as the next part's, once [`check`](Self::check) passes it: refused, and
    /// nothing taken, otherwise.
    pub fn take(&mut self, name: &str) -> Result<()> {
        self.check(name)?;
        for above in folders(name) {
            let spelled = || above.to_owned();
            self.folders.entry(folded(above)).or_insert_with(spelled);
        }
        self.parts.insert(folded(name));
        if self.folder.is_none() {
            let (folder, _) = name.split_once('/').unwrap_or((name, ""));
            self.folder = Some(folder.to_owned());
        }
        Ok(())
    }

    /// Whether `name` is one of the parts taken, as Windows compares names.
    pub fn has(&self, name: &str) -> bool {
        self.parts.contains(&folded(name))
    }
}

/// The folders that `name`, a part's, is in: its artifact's, and each below it.
fn folders(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(at, _)| &name[..at])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact::{ArtifactKind, NewArtifact};
    use tetera_core::{Id, UtcTime};

    #[test]
    fn the_first_part_names_the_folder_and_the_rest_are_in_it() {
        let mut names = PartNames::new();
        assert!((names.folder(), names.len(), names.is_empty()) == (None, 0, true));
        names.take("mosaic_files/12/3_4.jpeg").unwrap();
        names.take("mosaic_files/12/3_5.jpeg").unwrap();
        names.take("mosaic_files/11/0_0.jpeg").unwrap();
        assert_eq!((names.folder(), names.len()), (Some("mosaic_files"), 3));
        assert!(names.has("Mosaic_Files/12/3_4.JPEG"));
        assert!(!names.has("mosaic_files/12"));
        let refused = names.take("tiles/13/0_0.jpeg").unwrap_err();
        assert!(
            refused.message().contains("isn't in its artifact's folder"),
            "{refused}"
        );
        let refused = names.take("Mosaic_Files/13/0_0.jpeg").unwrap_err();
        assert!(
            refused
                .message()
                .contains("which the parts before it spell"),
            "{refused}"
        );
        assert_eq!(names.len(), 3, "a part refused takes nothing");
    }

    #[test]
    fn a_part_is_written_once_and_is_no_folder_of_another() {
        let mut names = PartNames::new();
        names.take("f/a/b").unwrap();
        for (bad, why) in [
            ("f/a/b", "is written already"),
            ("f/a/B", "is written already"),
            ("f/a", "is a folder of other parts"),
            ("f/A", "is a folder of other parts"),
            ("F/a/c", "which the parts before it spell `f`"),
            ("f/A/c", "which the parts before it spell `f/a`"),
            ("f/a/b/c", "is below another part"),
            ("f/a/B/c/d", "is below another part"),
            ("f/a//b", "1 to 64 characters"),
            ("f/../a", "can't begin or end with a dot"),
        ] {
            let refused = names.check(bad).expect_err(bad);
            assert!(refused.message().contains(why), "{bad}: {refused}");
        }
        names.take("f/a/c").unwrap();
        names.take("f/b").unwrap();
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn the_records_say_their_parts() {
        let new = NewArtifact::new("mosaic.dzi", ArtifactKind::Pyramid, "application/xml");
        let at = UtcTime::from_unix_nanos(1_797_897_600_000_000_000);
        let artifact = Artifact::of(&new, Id::new(), b"<Image/>", at);
        let parts = Parts::new(artifact.clone(), "mosaic_files", 2, 7);
        let json = serde_json::to_value(&parts).unwrap();
        assert_eq!(json["folder"], "mosaic_files");
        assert_eq!(
            (json["count"].as_u64(), json["bytes"].as_u64()),
            (Some(2), Some(7))
        );
        assert_eq!(serde_json::from_value::<Parts>(json).unwrap(), parts);
        let part = Part::new("mosaic_files/0/0_0.jpeg", 3);
        let json = serde_json::to_value(&part).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"name": "mosaic_files/0/0_0.jpeg", "bytes": 3})
        );
    }
}
