//! The settings store's contract: `MemorySettings` passes it, and a store that breaks each
//! of its rules on purpose fails the check that guards that rule.

use std::panic::{self, AssertUnwindSafe};
use tetera_core::Result;
use tetera_ui_api::contract::{self, CHECKS};
use tetera_ui_api::{MemorySettings, OwnerId, SettingsStore, Stored};

#[test]
fn the_memory_store_keeps_every_rule() {
    contract::all(&|| Box::new(MemorySettings::new()));
}

/// How a flawed store breaks a rule.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Flaw {
    /// None: it keeps every rule.
    None,
    /// It starts with settings kept for `camera`.
    Seeded,
    /// It keeps one owner's settings for every owner.
    OneForAll,
    /// It keeps what a failed update was given, as if it had succeeded.
    KeepsFailures,
    /// It doesn't forget what it removes.
    Remembers,
}

/// A `MemorySettings` that breaks one rule, its flaw.
struct Flawed {
    inner: MemorySettings,
    flaw: Flaw,
}

impl Flawed {
    fn new(flaw: Flaw) -> Self {
        let inner = MemorySettings::new();
        if flaw == Flaw::Seeded {
            let seed = Stored::new(1, serde_json::json!({})).unwrap();
            inner.save(&OwnerId::new("camera").unwrap(), seed).unwrap();
        }
        Self { inner, flaw }
    }

    fn owner<'a>(&self, owner: &'a OwnerId) -> std::borrow::Cow<'a, OwnerId> {
        match self.flaw {
            Flaw::OneForAll => std::borrow::Cow::Owned(OwnerId::new("everyone").unwrap()),
            _ => std::borrow::Cow::Borrowed(owner),
        }
    }
}

impl SettingsStore for Flawed {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        self.inner.load(&self.owner(owner))
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        let owner = self.owner(owner);
        let mut failed = None;
        let after = self.inner.update(
            &owner,
            &mut |kept| match (self.flaw, change(kept.clone())) {
                (Flaw::KeepsFailures, Err(err)) => {
                    failed = Some(err);
                    Ok(kept.map(|k| Stored::new(k.version + 1, k.values.into()).unwrap()))
                }
                (Flaw::Remembers, Ok(None)) => Ok(kept),
                (_, result) => result,
            },
        );
        failed.map_or(after, Err)
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        self.inner.owners()
    }
}

/// What the check `name` says of a store with `flaw`: `None` if it passes.
fn verdict(name: &str, flaw: Flaw) -> Option<String> {
    let (_, check) = CHECKS.iter().find(|(n, _)| *n == name).expect("a check");
    let store = Flawed::new(flaw);
    let cause = panic::catch_unwind(AssertUnwindSafe(|| check(&store))).err()?;
    let said = cause.downcast_ref::<String>().cloned();
    Some(
        said.or_else(|| cause.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default(),
    )
}

#[test]
fn each_flaw_fails_the_check_that_guards_its_rule() {
    for (name, _) in CHECKS {
        assert_eq!(
            verdict(name, Flaw::None),
            None,
            "{name} fails a store with no flaw"
        );
    }
    let cases = [
        (
            Flaw::Seeded,
            "nothing_is_kept_at_first",
            "it loads settings never saved",
        ),
        (
            Flaw::OneForAll,
            "what_is_saved_loads_back_for_its_owner",
            "it loads the camera's settings wrong",
        ),
        (
            Flaw::KeepsFailures,
            "an_update_that_fails_changes_nothing",
            "a failed update changed it",
        ),
        (
            Flaw::Remembers,
            "removing_forgets",
            "removing again says there were settings",
        ),
    ];
    for (flaw, name, says) in cases {
        let said = verdict(name, flaw).unwrap_or_else(|| panic!("{flaw:?} passes {name}"));
        assert!(
            said.contains(says),
            "{flaw:?} fails {name} saying {said:?}, not {says:?}"
        );
    }
    let named = panic::catch_unwind(|| contract::all(&|| Box::new(Flawed::new(Flaw::Remembers))));
    let said = named.unwrap_err().downcast::<String>().unwrap();
    assert!(
        said.starts_with("the settings store's contract, removing_forgets: "),
        "{said}"
    );
}
