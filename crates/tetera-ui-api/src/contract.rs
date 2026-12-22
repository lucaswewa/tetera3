//! The rules every [`SettingsStore`] keeps, as checks a store's tests run: [`all`] runs
//! each on a store of its own, and names the one that fails. [`MemorySettings`] passes
//! them here; P1.18's store on files passes them in its own tests.
//!
//! ```
//! tetera_ui_api::contract::all(&|| Box::new(tetera_ui_api::MemorySettings::new()));
//! ```
//!
//! [`MemorySettings`]: crate::MemorySettings

use crate::settings::{OwnerId, Stored};
use crate::store::SettingsStore;
use serde_json::json;
use std::panic::{self, AssertUnwindSafe};
use tetera_core::Error;

/// A check of the suite.
pub type Check = fn(&dyn SettingsStore);

/// Every check, by name.
pub const CHECKS: [(&str, Check); 5] = [
    ("nothing_is_kept_at_first", nothing_is_kept_at_first),
    (
        "what_is_saved_loads_back_for_its_owner",
        what_is_saved_loads_back_for_its_owner,
    ),
    (
        "an_update_that_fails_changes_nothing",
        an_update_that_fails_changes_nothing,
    ),
    ("updates_at_once_lose_nothing", updates_at_once_lose_nothing),
    ("removing_forgets", removing_forgets),
];

/// Runs every check, each on a store `make` gives, with nothing in it; panics naming the
/// first that fails, and what went wrong.
pub fn all(make: &dyn Fn() -> Box<dyn SettingsStore>) {
    for (name, check) in CHECKS {
        let store = make();
        let Err(cause) = panic::catch_unwind(AssertUnwindSafe(|| check(&*store))) else {
            continue;
        };
        let said = match (cause.downcast_ref::<String>(), cause.downcast_ref::<&str>()) {
            (Some(said), _) => said.as_str(),
            (None, Some(said)) => said,
            (None, None) => "it panicked",
        };
        panic!("the settings store's contract, {name}: {said}");
    }
}

fn owner(id: &str) -> OwnerId {
    OwnerId::new(id).expect("the suite's owners are owner ids")
}

fn stored(version: u32, n: i64) -> Stored {
    Stored::new(version, json!({ "n": n })).expect("an object")
}

/// A store with nothing saved keeps nothing, for any owner.
pub fn nothing_is_kept_at_first(store: &dyn SettingsStore) {
    assert_eq!(
        store.load(&owner("camera")).unwrap(),
        None,
        "it loads settings never saved"
    );
    assert_eq!(
        store.owners().unwrap(),
        [],
        "it lists owners with nothing saved"
    );
}

/// What is saved for an owner loads back as it was, for that owner alone, and replaces
/// what was saved before; owners are listed in order.
pub fn what_is_saved_loads_back_for_its_owner(store: &dyn SettingsStore) {
    let (stage, camera) = (owner("stage"), owner("camera"));
    store.save(&stage, stored(1, 1)).unwrap();
    store.save(&camera, stored(2, 2)).unwrap();
    store.save(&stage, stored(3, 3)).unwrap();
    let loads = |o: &OwnerId| store.load(o).unwrap();
    assert_eq!(
        loads(&stage),
        Some(stored(3, 3)),
        "it loads the stage's settings wrong"
    );
    assert_eq!(
        loads(&camera),
        Some(stored(2, 2)),
        "it loads the camera's settings wrong"
    );
    assert_eq!(
        loads(&owner("other")),
        None,
        "it loads settings saved for another owner"
    );
    assert_eq!(
        store.owners().unwrap(),
        [camera, stage],
        "it lists its owners wrong"
    );
}

/// An update is given what is kept and keeps what it returns; one that fails changes
/// nothing, and its error comes back.
pub fn an_update_that_fails_changes_nothing(store: &dyn SettingsStore) {
    let camera = owner("camera");
    store.save(&camera, stored(1, 1)).unwrap();
    let mut given = None;
    let after = store.update(&camera, &mut |kept| {
        given = kept;
        Ok(Some(stored(1, 2)))
    });
    assert_eq!(
        given,
        Some(stored(1, 1)),
        "an update isn't given what is kept"
    );
    assert_eq!(
        after.unwrap(),
        Some(stored(1, 2)),
        "an update doesn't give what it kept"
    );
    let failed = store.update(&camera, &mut |_| Err(Error::busy("no")));
    let said = failed.map_err(|e| e.message().to_owned());
    assert_eq!(
        said,
        Err("no".into()),
        "a failed update doesn't give its change's error"
    );
    assert_eq!(
        store.load(&camera).unwrap(),
        Some(stored(1, 2)),
        "a failed update changed it"
    );
}

/// Updates from many threads at once each see the one before: none is lost.
pub fn updates_at_once_lose_nothing(store: &dyn SettingsStore) {
    let camera = owner("camera");
    let (threads, each) = (8, 50);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                for _ in 0..each {
                    let mut add = |kept: Option<Stored>| {
                        let n = kept.and_then(|k| k.values["n"].as_i64()).unwrap_or(0);
                        Ok(Some(stored(1, n + 1)))
                    };
                    store.update(&camera, &mut add).unwrap();
                }
            });
        }
    });
    let n = store.load(&camera).unwrap().map(|k| k.values["n"].clone());
    assert_eq!(n, Some(json!(threads * each)), "updates at once were lost");
}

/// Removing forgets an owner's settings, and says whether there were any.
pub fn removing_forgets(store: &dyn SettingsStore) {
    let (camera, stage) = (owner("camera"), owner("stage"));
    store.save(&camera, stored(1, 1)).unwrap();
    store.save(&stage, stored(1, 2)).unwrap();
    assert!(
        store.remove(&camera).unwrap(),
        "removing doesn't say there were settings"
    );
    assert!(
        !store.remove(&camera).unwrap(),
        "removing again says there were settings"
    );
    assert_eq!(
        store.load(&camera).unwrap(),
        None,
        "removed settings still load"
    );
    assert_eq!(
        store.load(&stage).unwrap(),
        Some(stored(1, 2)),
        "removing took another's"
    );
    assert_eq!(
        store.owners().unwrap(),
        [stage],
        "a removed owner is still listed"
    );
}
