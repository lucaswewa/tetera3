//! A calibration's record, and its keeping in the settings store.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tetera_core::{Error, Result};
use tetera_ui_api::{OwnerId, SettingsStore, Stored};

/// What every calibration's owner starts with: `calibration.camera_stage_mapping`.
pub const PREFIX: &str = "calibration.";

/// What a calibration found, as it is kept: its JSON is the values kept for [`OWNER`], in
/// [`VERSION`].
///
/// [`OWNER`]: Record::OWNER
/// [`VERSION`]: Record::VERSION
pub trait Record: Serialize + DeserializeOwned {
    /// Its owner in the settings store: [`PREFIX`] and its name, such as
    /// `calibration.stage`.
    const OWNER: &'static str;

    /// The version of its shape, from 1: one more each time the shape changes, so that one
    /// kept in another is taken as missing.
    const VERSION: u32;
}

/// `R`'s owner, as the settings store names it: [`ErrorKind::InvalidArgument`] if it isn't
/// an owner's ID, or doesn't start with [`PREFIX`].
///
/// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
pub fn owner<R: Record>() -> Result<OwnerId> {
    match R::OWNER.strip_prefix(PREFIX) {
        Some(name) if !name.is_empty() => OwnerId::new(R::OWNER),
        _ => Err(Error::invalid_argument(format!(
            "a calibration's owner starts with `{PREFIX}`, not `{}`",
            R::OWNER
        ))),
    }
}

/// `R`, as it is kept in `store`: `None` if none is kept, or if the one kept is of another
/// version or doesn't read, which the log says.
pub fn load<R: Record>(store: &dyn SettingsStore) -> Result<Option<R>> {
    let owner = owner::<R>()?;
    let Some(stored) = store.load(&owner)? else {
        return Ok(None);
    };
    if stored.version != R::VERSION {
        tracing::warn!(
            %owner,
            kept = stored.version,
            read = R::VERSION,
            "the calibration is taken as missing: it was kept in a version this server doesn't read"
        );
        return Ok(None);
    }
    match serde_json::from_value(Value::Object(stored.values)) {
        Ok(record) => Ok(Some(record)),
        Err(error) => {
            tracing::warn!(%owner, %error, "the calibration is taken as missing: it doesn't read");
            Ok(None)
        }
    }
}

/// Keeps `record` in `store`, whole, in place of what was: what its workflow does once a run
/// succeeds. A record whose JSON isn't an object is refused.
pub fn save<R: Record>(store: &dyn SettingsStore, record: &R) -> Result<()> {
    let owner = owner::<R>()?;
    let values = serde_json::to_value(record)
        .map_err(|e| Error::internal(format!("the calibration `{owner}` as JSON: {e}")))?;
    let stored = Stored::new(R::VERSION, values).map_err(|_| {
        Error::invalid_argument(format!("the calibration `{owner}` isn't a JSON object"))
    })?;
    store.save(&owner, stored)
}

/// Forgets `R` in `store`: whether one was kept.
pub fn forget<R: Record>(store: &dyn SettingsStore) -> Result<bool> {
    store.remove(&owner::<R>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;
    use tetera_core::ErrorKind;
    use tetera_ui_api::MemorySettings;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Found {
        travel: [i64; 2],
    }

    impl Record for Found {
        const OWNER: &'static str = "calibration.found";
        const VERSION: u32 = 2;
    }

    fn kept(store: &MemorySettings) -> Option<Stored> {
        store.load(&OwnerId::new(Found::OWNER).unwrap()).unwrap()
    }

    #[test]
    fn a_record_is_kept_for_its_owner_in_its_version_and_read_back() {
        let store = MemorySettings::new();
        assert_eq!(load::<Found>(&store).unwrap(), None);
        let found = Found {
            travel: [-4000, 5200],
        };
        save(&store, &found).unwrap();
        let stored = kept(&store).expect("kept");
        assert_eq!(stored.version, 2);
        assert_eq!(
            Value::Object(stored.values),
            json!({"travel": [-4000, 5200]})
        );
        assert_eq!(load::<Found>(&store).unwrap(), Some(found));
    }

    #[test]
    fn a_record_is_kept_whole_in_place_of_what_was() {
        let store = MemorySettings::new();
        let owner = OwnerId::new(Found::OWNER).unwrap();
        let old = json!({"travel": [1, 2], "left": true});
        store.save(&owner, Stored::new(2, old).unwrap()).unwrap();
        save(&store, &Found { travel: [3, 4] }).unwrap();
        let values = Value::Object(kept(&store).unwrap().values);
        assert_eq!(values, json!({"travel": [3, 4]}));
    }

    #[test]
    fn one_kept_in_another_version_or_that_doesnt_read_is_missing() {
        let store = MemorySettings::new();
        let owner = OwnerId::new(Found::OWNER).unwrap();
        let older = Stored::new(1, json!({"travel": [1, 2]})).unwrap();
        store.save(&owner, older).unwrap();
        assert_eq!(load::<Found>(&store).unwrap(), None, "another version");
        let wrong = Stored::new(2, json!({"travel": "far"})).unwrap();
        store.save(&owner, wrong).unwrap();
        assert_eq!(
            load::<Found>(&store).unwrap(),
            None,
            "a shape it doesn't read"
        );
        assert!(
            kept(&store).is_some(),
            "left as it was, for the next run to replace"
        );
    }

    #[test]
    fn a_record_is_forgotten() {
        let store = MemorySettings::new();
        assert!(!forget::<Found>(&store).unwrap());
        save(&store, &Found { travel: [0, 1] }).unwrap();
        assert!(forget::<Found>(&store).unwrap());
        assert_eq!(kept(&store), None);
    }

    #[test]
    fn an_owner_outside_the_calibrations_is_refused() {
        #[derive(Debug, Serialize, Deserialize)]
        struct Stray;
        impl Record for Stray {
            const OWNER: &'static str = "stage";
            const VERSION: u32 = 1;
        }
        #[derive(Serialize, Deserialize)]
        struct Bare;
        impl Record for Bare {
            const OWNER: &'static str = "calibration.";
            const VERSION: u32 = 1;
        }
        let store = MemorySettings::new();
        assert_eq!(
            save(&store, &Stray).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
        assert_eq!(
            load::<Stray>(&store).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
        assert_eq!(
            forget::<Bare>(&store).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
        assert_eq!(store.owners().unwrap(), Vec::<OwnerId>::new());
    }

    #[test]
    fn a_record_that_isnt_an_object_is_refused() {
        #[derive(Serialize, Deserialize)]
        struct Bare(u32);
        impl Record for Bare {
            const OWNER: &'static str = "calibration.bare";
            const VERSION: u32 = 1;
        }
        let store = MemorySettings::new();
        let refused = save(&store, &Bare(3)).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert!(
            refused.to_string().contains("calibration.bare"),
            "{refused}"
        );
    }
}
