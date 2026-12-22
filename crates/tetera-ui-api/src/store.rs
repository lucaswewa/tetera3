//! Where settings are kept: the [`SettingsStore`] trait, by owner, and [`MemorySettings`],
//! a store in memory for tests. P1.18 keeps them in files under the data root. Every store
//! passes [`contract::all`](crate::contract::all).

use crate::settings::{OwnerId, Stored};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tetera_core::Result;

/// Keeps each owner's settings, as written: their values and their version. It knows
/// nothing of what they mean; [`Settings`](crate::Settings) migrates and checks them.
///
/// Its rules, which [`contract`](crate::contract) checks:
///
/// - **Nothing is kept for an owner** until something is saved for it.
/// - **What is saved loads back** as it was, for that owner alone.
/// - **An update is one step:** no other change to the owner's settings comes between
///   what it is given and what it keeps, and one that fails changes nothing.
/// - **Removing forgets,** and says whether there was anything to forget.
pub trait SettingsStore: Send + Sync {
    /// What is kept for `owner`, as written: `None` if nothing is.
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>>;

    /// Changes what is kept for `owner` in one step: `change` is given what is kept, and
    /// returns what to keep, `None` to keep nothing. Gives what is kept after. If `change`
    /// fails, nothing changes, and its error is returned.
    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>>;

    /// Every owner with settings kept, in order.
    fn owners(&self) -> Result<Vec<OwnerId>>;

    /// Keeps `stored` for `owner`, in place of what was.
    fn save(&self, owner: &OwnerId, stored: Stored) -> Result<()> {
        let mut stored = Some(stored);
        self.update(owner, &mut |_| Ok(stored.take())).map(drop)
    }

    /// Forgets what is kept for `owner`: whether anything was.
    fn remove(&self, owner: &OwnerId) -> Result<bool> {
        let mut was = false;
        self.update(owner, &mut |kept| {
            was = kept.is_some();
            Ok(None)
        })?;
        Ok(was)
    }
}

/// Settings kept in memory, for tests: it keeps every rule of [`SettingsStore`].
#[derive(Debug, Default)]
pub struct MemorySettings {
    kept: Mutex<BTreeMap<OwnerId, Stored>>,
}

impl MemorySettings {
    /// A store with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, BTreeMap<OwnerId, Stored>> {
        // A change that panicked changed nothing: it is applied only once it returns.
        (self.kept.lock()).unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl SettingsStore for MemorySettings {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        Ok(self.kept().get(owner).cloned())
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        let mut kept = self.kept();
        match change(kept.get(owner).cloned())? {
            Some(stored) => kept.insert(owner.clone(), stored.clone()).map(drop),
            None => kept.remove(owner).map(drop),
        };
        Ok(kept.get(owner).cloned())
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        Ok(self.kept().keys().cloned().collect())
    }
}
