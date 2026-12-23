//! The settings store the server keeps its settings in: each owner's in a file of its own,
//! `<owner>.json`, in the data root's `settings` folder, as `tetera-ui-api`'s
//! [`SettingsStore`] has them, their version and their values.
//!
//! - **A file is written whole or not at all.** It is written beside itself, as
//!   `<owner>.json.part`, flushed to the disk, and then renamed over the one it replaces, as
//!   Tetera's settings file was. A stop cut short leaves the file as it was, and a part,
//!   which the next start removes.
//! - **One change at a time.** A lock in the store keeps a change from coming between what an
//!   update is given and what it keeps. It is the process's alone: P1.06's jobs lock keeps a
//!   second server off the data root.
//! - **A file that can't be read** is an error naming it, for its owner alone. Saving over
//!   it, or removing it, still works, as neither reads it first, so a person can reset it.
//! - **A file whose name is no owner's** is no one's settings, and isn't listed.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, Result};
use tetera_ui_api::{OwnerId, SettingsStore, Stored};

/// The extension of an owner's file.
const EXTENSION: &str = "json";

/// What a file being written ends in, until it is renamed over the one it replaces.
const PART: &str = ".json.part";

/// Settings kept in files, one for each owner, in a folder: the server's store.
///
/// ```
/// use serde_json::json;
/// use tetera_api_system::FileSettings;
/// use tetera_ui_api::{OwnerId, SettingsStore, Stored};
///
/// let folder = std::env::temp_dir().join(format!("tetera-settings-doc-{}", std::process::id()));
/// let display = OwnerId::new("app.display")?;
/// let store = FileSettings::open(&folder)?;
/// store.save(&display, Stored::new(1, json!({"theme": "dark"}))?)?;
///
/// let reopened = FileSettings::open(&folder)?;
/// assert_eq!(reopened.load(&display)?.unwrap().values["theme"], "dark");
/// # std::fs::remove_dir_all(&folder).unwrap();
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Debug)]
pub struct FileSettings {
    /// The folder the files are in.
    folder: PathBuf,
    /// Held through each read and change, so that they come one at a time.
    one: Mutex<()>,
}

impl FileSettings {
    /// The store in `folder`, made if there is none, with the parts of writes a stop cut
    /// short removed: [`ErrorKind::Internal`](tetera_core::ErrorKind) if it can't be made or
    /// read.
    pub fn open(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder).map_err(|e| {
            Error::internal(format!(
                "the settings folder {} can't be made: {e}",
                folder.display()
            ))
        })?;
        for entry in listed(folder)? {
            if entry.ends_with(PART) {
                let part = folder.join(&entry);
                if let Err(e) = fs::remove_file(&part) {
                    tracing::warn!("a part of a settings file, {}, stays: {e}", part.display());
                }
            }
        }
        Ok(Self {
            folder: folder.to_owned(),
            one: Mutex::new(()),
        })
    }

    /// The folder the files are in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The file `owner`'s settings are kept in.
    pub fn path(&self, owner: &OwnerId) -> PathBuf {
        self.folder.join(format!("{owner}.{EXTENSION}"))
    }

    /// Holds the store, so that nothing else reads or changes it meanwhile.
    fn one(&self) -> MutexGuard<'_, ()> {
        // What a change that panicked was writing is in its part, never in the file.
        self.one.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `owner`'s file holds, if there is one.
    fn read(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        let path = self.path(owner);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(Error::internal(format!(
                    "`{owner}`'s settings can't be read from {}: {e}",
                    path.display()
                )));
            }
        };
        serde_json::from_str(&text).map(Some).map_err(|e| {
            Error::internal(format!(
                "`{owner}`'s settings in {} aren't settings: {e}; saving or resetting them \
                 replaces the file",
                path.display()
            ))
        })
    }

    /// Writes `stored` as `owner`'s file, whole: into its part, flushed, then renamed over
    /// the file.
    fn write(&self, owner: &OwnerId, stored: &Stored) -> Result<()> {
        let path = self.path(owner);
        let part = self.folder.join(format!("{owner}{PART}"));
        let failed = |what: &str, e: &dyn std::fmt::Display| {
            Error::internal(format!(
                "`{owner}`'s settings can't be {what} {}: {e}",
                path.display()
            ))
        };
        let mut text =
            serde_json::to_string_pretty(stored).map_err(|e| failed("written to", &e))?;
        text.push('\n');
        let written = File::create(&part).and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        });
        if let Err(e) = written.and_then(|()| fs::rename(&part, &path)) {
            let _ = fs::remove_file(&part);
            return Err(failed("written to", &e));
        }
        Ok(())
    }

    /// Removes `owner`'s file: whether there was one.
    fn delete(&self, owner: &OwnerId) -> Result<bool> {
        let path = self.path(owner);
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::internal(format!(
                "`{owner}`'s settings can't be removed from {}: {e}",
                path.display()
            ))),
        }
    }
}

impl SettingsStore for FileSettings {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        let _one = self.one();
        self.read(owner)
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        let _one = self.one();
        let next = change(self.read(owner)?)?;
        match &next {
            Some(stored) => self.write(owner, stored)?,
            None => {
                self.delete(owner)?;
            }
        }
        Ok(next)
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        let _one = self.one();
        let suffix = format!(".{EXTENSION}");
        let mut owners: Vec<OwnerId> = listed(&self.folder)?
            .iter()
            .filter_map(|name| OwnerId::new(name.strip_suffix(&suffix)?).ok())
            .filter(|owner| self.path(owner).is_file())
            .collect();
        owners.sort();
        Ok(owners)
    }

    // Neither reads what is kept, so a file that can't be read can still be replaced, or
    // removed.
    fn save(&self, owner: &OwnerId, stored: Stored) -> Result<()> {
        let _one = self.one();
        self.write(owner, &stored)
    }

    fn remove(&self, owner: &OwnerId) -> Result<bool> {
        let _one = self.one();
        self.delete(owner)
    }
}

/// The names of what is in `folder`, each one that is a name on this system.
fn listed(folder: &Path) -> Result<Vec<String>> {
    let entries = fs::read_dir(folder).map_err(|e| {
        Error::internal(format!(
            "the settings folder {} can't be read: {e}",
            folder.display()
        ))
    })?;
    Ok(entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use serde_json::json;
    use tetera_core::ErrorKind;

    fn owner(id: &str) -> OwnerId {
        OwnerId::new(id).unwrap()
    }

    fn stored(version: u32, values: serde_json::Value) -> Stored {
        Stored::new(version, values).unwrap()
    }

    #[test]
    fn it_keeps_the_rules_of_a_settings_store() {
        let folders = Mutex::new(Vec::new());
        tetera_ui_api::contract::all(&|| {
            let scratch = Scratch::new();
            let store = FileSettings::open(scratch.path()).unwrap();
            folders.lock().unwrap().push(scratch);
            Box::new(store)
        });
    }

    #[test]
    fn settings_survive_a_restart_as_a_file_a_person_can_read() {
        let scratch = Scratch::new();
        let display = owner("app.display");
        let kept = stored(2, json!({"theme": "dark", "accent": "teal"}));
        FileSettings::open(scratch.path())
            .unwrap()
            .save(&display, kept.clone())
            .unwrap();

        let reopened = FileSettings::open(scratch.path()).unwrap();
        assert_eq!(reopened.load(&display).unwrap(), Some(kept));
        assert_eq!(reopened.owners().unwrap(), vec![display.clone()]);
        let text = fs::read_to_string(scratch.path().join("app.display.json")).unwrap();
        assert_eq!(
            text,
            "{\n  \"version\": 2,\n  \"values\": {\n    \"theme\": \"dark\",\n    \
             \"accent\": \"teal\"\n  }\n}\n",
            "it should be JSON, its keys in the order they were written, ending in LF"
        );
    }

    #[test]
    fn the_folder_is_made_and_the_parts_of_a_write_cut_short_are_removed() {
        let scratch = Scratch::new();
        let folder = scratch.path().join("data").join("settings");
        let store = FileSettings::open(&folder).unwrap();
        store
            .save(&owner("camera"), stored(1, json!({"n": 1})))
            .unwrap();
        // A stop between the part's write and its rename.
        fs::write(folder.join("camera.json.part"), "{\"version\": 1, \"val").unwrap();

        let reopened = FileSettings::open(&folder).unwrap();
        assert!(!folder.join("camera.json.part").exists(), "the part stays");
        assert_eq!(
            reopened.load(&owner("camera")).unwrap(),
            Some(stored(1, json!({"n": 1}))),
            "the part replaced the file"
        );
    }

    #[test]
    fn a_file_that_cant_be_read_is_an_error_for_its_owner_alone_until_it_is_replaced() {
        let scratch = Scratch::new();
        let store = FileSettings::open(scratch.path()).unwrap();
        let (camera, stage) = (owner("camera"), owner("stage"));
        store.save(&stage, stored(1, json!({"n": 1}))).unwrap();
        fs::write(store.path(&camera), "not settings").unwrap();

        let err = store.load(&camera).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Internal);
        assert!(err.to_string().contains("camera.json"), "{err}");
        let failed = store.update(&camera, &mut |_| Ok(None)).unwrap_err();
        assert_eq!(failed.kind(), ErrorKind::Internal);
        assert!(store.path(&camera).exists(), "a failed update removed it");
        assert_eq!(
            store.load(&stage).unwrap(),
            Some(stored(1, json!({"n": 1}))),
            "another owner's settings went with it"
        );

        assert!(store.remove(&camera).unwrap(), "it said there was nothing");
        assert_eq!(store.load(&camera).unwrap(), None);
        fs::write(store.path(&camera), "not settings").unwrap();
        store.save(&camera, stored(1, json!({"n": 2}))).unwrap();
        assert_eq!(
            store.load(&camera).unwrap(),
            Some(stored(1, json!({"n": 2})))
        );
    }

    #[test]
    fn only_files_named_for_an_owner_are_owners() {
        let scratch = Scratch::new();
        let store = FileSettings::open(scratch.path()).unwrap();
        store.save(&owner("stage"), stored(1, json!({}))).unwrap();
        fs::write(scratch.path().join("readme.txt"), "").unwrap();
        fs::write(scratch.path().join("Not An Owner.json"), "{}").unwrap();
        fs::create_dir(scratch.path().join("folder.json")).unwrap();
        assert_eq!(store.owners().unwrap(), vec![owner("stage")]);
    }

    #[test]
    fn a_write_that_fails_says_where_and_leaves_no_part() {
        let scratch = Scratch::new();
        let store = FileSettings::open(scratch.path()).unwrap();
        let camera = owner("camera");
        // A folder where the file would go: the rename over it fails.
        fs::create_dir(store.path(&camera)).unwrap();
        let err = store.save(&camera, stored(1, json!({}))).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Internal);
        assert!(err.to_string().contains("camera.json"), "{err}");
        assert!(
            !scratch.path().join("camera.json.part").exists(),
            "a part stays"
        );
    }
}
