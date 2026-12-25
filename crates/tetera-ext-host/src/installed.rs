//! The packages installed, in the data root's `extensions` folder (ADR-0028). Each change is
//! done at the next start, and each start makes the load plan.
//!
//! On disk:
//!
//! - **`extensions\.incoming\`:** packages arriving (P2.14), emptied at each start;
//! - **`extensions\<id>\state.json`:** the version installed, its package's SHA-256, whether
//!   it is enabled, and whether its removal is asked. It is written beside itself, then
//!   renamed over itself, so it is never read half-written;
//! - **`extensions\<id>\<version>\`:** the package, unpacked straight into the folder, which
//!   no state names until it is done. The state is the commit: no folder is renamed into
//!   place, as Windows refuses to while anything has a file in it open.
//!
//! **A start** carries out the removals asked, clears what a failure or a crash left (a
//! version no state names, a state half-written, a folder with no state), and reads each
//! package's manifest again, so that one this Tetera can no longer take is refused before it
//! is loaded. None of it stops the server: a removal that fails leaves the package unloaded,
//! and the next start tries again.

use crate::loading::{self, Loader};
use crate::manifest::Manifest;
use crate::names;
use crate::package::{MANIFEST, Package};
use crate::refusal::Guard;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::semver::Version;
use tetera_ext_api::{Extension, Registrar, extension, serde_json};

/// The packages' folder, in the data root.
pub const FOLDER: &str = "extensions";

/// Packages arriving, in the packages' folder.
pub const INCOMING: &str = ".incoming";

/// A package's state, in its extension's folder.
pub const STATE: &str = "state.json";

/// Where a state is written before it is renamed over the last.
const STATE_NEW: &str = "state.json.new";

/// A package's state, as `state.json` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The version installed: the folder a start loads.
    pub version: String,
    /// The SHA-256 of the package it came from, in hex.
    pub sha256: String,
    /// Whether a start loads it.
    pub enabled: bool,
    /// Whether the next start removes it.
    pub remove: bool,
}

/// What a start does with a package, and, once it has loaded them, what came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It loads: or, once loaded, it is.
    Load,
    /// It is disabled.
    Disabled,
    /// Its removal was asked: the start removes it.
    Removed,
    /// Its package, its loader or the registrar refused it, and why: an error of kind
    /// `InvalidArgument`.
    Refused {
        /// The package's guard that refused it, if one did.
        by: Option<Guard>,
        /// Why.
        why: String,
    },
    /// It failed, and why: its files are missing, its state can't be read, its removal or its
    /// loader failed.
    Failed(String),
}

impl Outcome {
    /// In words: `loads`, `disabled`, `removed`, `refused by its api guard: …`, `fails: …`.
    pub fn words(&self) -> String {
        match self {
            Outcome::Load => "loads".into(),
            Outcome::Disabled => "disabled".into(),
            Outcome::Removed => "removed".into(),
            Outcome::Refused {
                by: Some(guard),
                why,
            } => {
                format!("refused by its {guard} guard: {why}")
            }
            Outcome::Refused { by: None, why } => format!("refused: {why}"),
            Outcome::Failed(why) => format!("fails: {why}"),
        }
    }
}

/// A package in a load plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// Its extension's ID.
    pub id: String,
    /// Its state, unless it can't be read.
    pub state: Option<State>,
    /// Its manifest, as unpacked, if it could be read.
    pub manifest: Option<Manifest>,
    /// What the start does with it, or did.
    pub outcome: Outcome,
}

impl Planned {
    /// Its version, as its state names it: empty if its state can't be read.
    pub fn version(&self) -> &str {
        self.state.as_ref().map_or("", |s| s.version.as_str())
    }
}

/// A start's load plan: each package, by its ID, and what the start does with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The packages, by ID.
    pub extensions: Vec<Planned>,
}

impl Plan {
    /// The packages it loads.
    pub fn loading(&self) -> impl Iterator<Item = &Planned> {
        self.extensions
            .iter()
            .filter(|p| p.outcome == Outcome::Load)
    }

    /// The package of the extension `id`.
    pub fn get(&self, id: &str) -> Option<&Planned> {
        self.extensions.iter().find(|p| p.id == id)
    }
}

/// A package whose next start differs from this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// Its extension's ID.
    pub id: String,
    /// What this start planned: its version and outcome, or none if it wasn't installed.
    pub now: Side,
    /// What the next start will do, or none if it will be gone.
    pub next: Side,
}

/// A start's version and outcome for a package, or none if it isn't there.
pub type Side = Option<(String, Outcome)>;

/// What installing a package did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    /// The extension's ID.
    pub id: String,
    /// The version installed.
    pub version: String,
    /// The package's SHA-256, in hex.
    pub sha256: String,
    /// Whether it changed anything: false if the same package was installed already, with no
    /// removal asked for it to withdraw.
    pub changed: bool,
}

/// The packages installed: this start's plan, what came of each, and the changes for the
/// next. The extensions it loaded are kept for the server's life.
pub struct Extensions {
    root: PathBuf,
    /// The plan as this start made it, before anything was loaded.
    planned: Plan,
    /// The same, with what came of each package loaded.
    plan: Plan,
    loaded: Vec<Box<dyn Extension>>,
    changing: Mutex<()>,
    fail_at: Mutex<Option<String>>,
}

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extensions")
            .field("root", &self.root)
            .field("plan", &self.plan)
            .field("loaded", &self.loaded.len())
            .finish_non_exhaustive()
    }
}

fn failed(path: &Path, what: &str, e: std::io::Error) -> Error {
    Error::internal(format!("{} can't be {what}: {e}", path.display()))
}

impl Extensions {
    /// A start: the packages in `root`, the data root's `extensions`, made if missing. The
    /// incoming folder is emptied, the removals asked are carried out, what a failure or a
    /// crash left is cleared, and the load plan made. An error only if `root` can't be made or
    /// read.
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).map_err(|e| failed(root, "made", e))?;
        let incoming = root.join(INCOMING);
        if incoming.exists()
            && let Err(e) = fs::remove_dir_all(&incoming)
        {
            tracing::warn!("{} can't be emptied: {e}", incoming.display());
        }
        if let Err(e) = fs::create_dir_all(&incoming) {
            tracing::warn!("{} can't be made: {e}", incoming.display());
        }
        let plan = plan(root, true)?;
        for planned in &plan.extensions {
            match &planned.outcome {
                Outcome::Load => {
                    tracing::info!("package {} {}: loads", planned.id, planned.version())
                }
                other => tracing::warn!(
                    "package {} {}: {}",
                    planned.id,
                    planned.version(),
                    other.words()
                ),
            }
        }
        Ok(Self {
            root: root.to_owned(),
            planned: plan.clone(),
            plan,
            loaded: Vec::new(),
            changing: Mutex::new(()),
            fail_at: Mutex::new(None),
        })
    }

    /// Loads each package the plan loads, in the order of their IDs, through `loader`, into
    /// `registrar`: what came of each is the plan's from then on.
    pub(crate) fn load_with(&mut self, registrar: &mut Registrar, loader: &dyn Loader) {
        for planned in &mut self.plan.extensions {
            if planned.outcome != Outcome::Load {
                continue;
            }
            let Some(manifest) = &planned.manifest else {
                planned.outcome = Outcome::Failed("its manifest wasn't read".into());
                continue;
            };
            let folder = self.root.join(&planned.id).join(planned.version());
            match loading::load(manifest, &folder, registrar, loader) {
                Ok(extension) => {
                    tracing::info!("package {} {}: loaded", planned.id, planned.version());
                    self.loaded.push(extension);
                }
                Err(outcome) => {
                    tracing::warn!(
                        "package {} {}: {}",
                        planned.id,
                        planned.version(),
                        outcome.words()
                    );
                    planned.outcome = outcome;
                }
            }
        }
    }

    /// The folder they are in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder packages arrive in, emptied at each start.
    pub fn incoming(&self) -> PathBuf {
        self.root.join(INCOMING)
    }

    /// This start's plan, with what came of each package it loaded: [`Outcome::Load`] for
    /// one loaded, and why for one refused or failed.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// How many packages are installed at this start: those it didn't remove.
    pub fn installed(&self) -> usize {
        (self.plan.extensions.iter())
            .filter(|p| p.outcome != Outcome::Removed)
            .count()
    }

    /// How many extensions this start loaded from packages.
    pub fn loaded(&self) -> usize {
        self.loaded.len()
    }

    /// The load plan the next start will make, as things stand: nothing is changed.
    pub fn next(&self) -> Result<Plan> {
        plan(&self.root, false)
    }

    /// The packages whose next start differs from this one's, as this start planned it: a
    /// package that failed to load would fail the same way again, so it waits for nothing.
    pub fn pending(&self) -> Result<Vec<Pending>> {
        let next = self.next()?;
        let key = |p: &Planned| (p.version().to_owned(), p.outcome.clone());
        let mut ids: BTreeMap<&str, (Side, Side)> = BTreeMap::new();
        for p in &self.planned.extensions {
            // A removal this start carried out is done, not pending.
            if p.outcome != Outcome::Removed {
                ids.entry(&p.id).or_default().0 = Some(key(p));
            }
        }
        for p in &next.extensions {
            ids.entry(&p.id).or_default().1 = Some(key(p));
        }
        Ok(ids
            .into_iter()
            .filter(|(_, (now, next))| now != next)
            .map(|(id, (now, next))| Pending {
                id: id.to_owned(),
                now,
                next,
            })
            .collect())
    }

    /// Installs a package, read from `source`: read and checked under every guard first
    /// ([`Package::read`]), so that a package refused writes nothing; then unpacked into its
    /// version's folder, and its state written. A new extension is enabled; a new version of
    /// one installed keeps its being enabled or not, and withdraws a removal asked. The same
    /// package again changes nothing but a removal asked, which it withdraws; the same ID and
    /// version from another package is refused. Each takes effect at the next start.
    pub fn install<R: Read + Seek>(&self, mut source: R) -> Result<Install> {
        let package = Package::read(&mut source)?;
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let manifest = package.manifest();
        let id = manifest.id().to_owned();
        let version = manifest.version().to_string();
        let sha256 = package.sha256_hex();
        let folder = self.root.join(&id);
        let was = read_state(&folder)?;
        if let Some(was) = &was
            && names::fold(&was.version) == names::fold(&version)
        {
            if was.sha256 != sha256 {
                return Err(Error::invalid_argument(format!(
                    "{id} {version} is installed from another package; give this one another \
                     version"
                )));
            }
            // The same package again: it changes nothing but a removal asked, which it
            // withdraws.
            if was.remove {
                let state = State {
                    remove: false,
                    ..was.clone()
                };
                self.write_state(&folder, &state)?;
            }
            return Ok(Install {
                id,
                version: was.version.clone(),
                sha256,
                changed: was.remove,
            });
        }
        let target = folder.join(&version);
        if target.exists() {
            return Err(Error::busy(format!(
                "{id} {version} was installed before, and its folder is kept until the next start"
            )));
        }
        fs::create_dir_all(&folder).map_err(|e| failed(&folder, "made", e))?;
        let unpacked = package.unpack_with(&mut source, &target, &mut |entry| {
            self.fault(&format!("unpack {}", entry.name))
        });
        let state = State {
            version: version.clone(),
            sha256: sha256.clone(),
            enabled: was.as_ref().is_none_or(|w| w.enabled),
            remove: false,
        };
        if let Err(e) = unpacked.and_then(|()| self.write_state(&folder, &state)) {
            // Whatever can't be removed now, no state names, and the next start clears.
            let _ = fs::remove_dir_all(&target);
            if was.is_none() {
                let _ = fs::remove_dir_all(&folder);
            }
            return Err(e);
        }
        tracing::info!("package {id} {version} installed, for the next start");
        Ok(Install {
            id,
            version,
            sha256,
            changed: true,
        })
    }

    /// Enables the extension `id` from the next start, and withdraws a removal asked.
    pub fn enable(&self, id: &str) -> Result<State> {
        self.change(id, |s| {
            s.enabled = true;
            s.remove = false;
        })
    }

    /// Disables the extension `id` from the next start.
    pub fn disable(&self, id: &str) -> Result<State> {
        self.change(id, |s| s.enabled = false)
    }

    /// Asks the next start to remove the extension `id`. One whose state can't be read can be
    /// removed too.
    pub fn remove(&self, id: &str) -> Result<State> {
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = self.folder(id)?;
        let state = match read_state(&folder) {
            Ok(Some(state)) => State {
                remove: true,
                ..state
            },
            Ok(None) => return Err(not_installed(id)),
            Err(_) => State {
                version: String::new(),
                sha256: String::new(),
                enabled: false,
                remove: true,
            },
        };
        self.write_state(&folder, &state)?;
        Ok(state)
    }

    fn change(&self, id: &str, how: impl FnOnce(&mut State)) -> Result<State> {
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = self.folder(id)?;
        let mut state = read_state(&folder)?.ok_or_else(|| not_installed(id))?;
        how(&mut state);
        self.write_state(&folder, &state)?;
        Ok(state)
    }

    fn folder(&self, id: &str) -> Result<PathBuf> {
        // An ID is reverse DNS, so that it names a folder in the root and nothing outside it.
        extension::check_id(id).map_err(|_| not_installed(id))?;
        Ok(self.root.join(id))
    }

    /// Writes a state beside the last, then renames it over it.
    fn write_state(&self, folder: &Path, state: &State) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(state)
            .map_err(|e| Error::internal(format!("a state won't serialise: {e}")))?;
        let new = folder.join(STATE_NEW);
        let mut file = fs::File::create(&new).map_err(|e| failed(&new, "written", e))?;
        if let Err(e) = self.fault("state") {
            // Torn: half of it written, as a crash or a full disk might leave it.
            let _ = file.write_all(&bytes[..bytes.len() / 2]);
            return Err(e);
        }
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| failed(&new, "written", e))?;
        drop(file);
        let path = folder.join(STATE);
        fs::rename(&new, &path).map_err(|e| failed(&path, "renamed into place", e))
    }

    /// Makes the step `step` fail, for the tests; `None` for none.
    #[cfg(test)]
    pub(crate) fn fail_at(&self, step: Option<&str>) {
        *self.fail_at.lock().unwrap_or_else(PoisonError::into_inner) = step.map(str::to_owned);
    }

    fn fault(&self, step: &str) -> Result<()> {
        let fail_at = self.fail_at.lock().unwrap_or_else(PoisonError::into_inner);
        if fail_at.as_deref() == Some(step) {
            return Err(Error::internal(format!("a fault at `{step}`")));
        }
        Ok(())
    }
}

fn not_installed(id: &str) -> Error {
    Error::not_found(format!("no extension `{id}` is installed"))
}

/// A package's state: none if it has no state file, an error if it can't be read.
fn read_state(folder: &Path) -> Result<Option<State>> {
    let path = folder.join(STATE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed(&path, "read", e)),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| Error::invalid_argument(format!("its state can't be read: {e}")))
}

/// The load plan of the packages in `root`. If `act`, the removals are carried out and the
/// leftovers cleared, as at a start; otherwise nothing is changed. An error only if `root`
/// can't be read.
fn plan(root: &Path, act: bool) -> Result<Plan> {
    let entries = fs::read_dir(root).map_err(|e| failed(root, "read", e))?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| failed(root, "read", e))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // Only an extension's folder: anything else in the folder isn't Tetera's.
        if entry.path().is_dir() && extension::check_id(&name).is_ok() {
            ids.push(name);
        }
    }
    ids.sort();
    Ok(Plan {
        extensions: ids
            .iter()
            .filter_map(|id| plan_one(root, id, act))
            .collect(),
    })
}

/// The package of the extension `id` in a load plan: none if it has no state, as an
/// install that stopped before its first state leaves it, whose folder a start clears.
fn plan_one(root: &Path, id: &str, act: bool) -> Option<Planned> {
    let folder = root.join(id);
    let state = match read_state(&folder) {
        Ok(Some(state)) => state,
        Ok(None) => {
            if act && let Err(e) = fs::remove_dir_all(&folder) {
                tracing::warn!(
                    "{}, which no state names, can't be removed: {e}",
                    folder.display()
                );
            }
            return None;
        }
        Err(e) => {
            return Some(Planned {
                id: id.to_owned(),
                state: None,
                manifest: None,
                outcome: Outcome::Failed(e.message().to_owned()),
            });
        }
    };
    let mut planned = Planned {
        id: id.to_owned(),
        state: Some(state.clone()),
        manifest: None,
        outcome: Outcome::Load,
    };
    if state.remove {
        // What the next start will do, if this isn't a start.
        planned.outcome = Outcome::Removed;
        if act && let Err(e) = fs::remove_dir_all(&folder) {
            planned.outcome = Outcome::Failed(format!(
                "its removal failed, and the next start tries again: {} can't be removed: {e}",
                folder.display()
            ));
        }
        return Some(planned);
    }
    if Version::parse(&state.version).is_err() {
        planned.outcome = Outcome::Failed(format!(
            "its state names the version `{}`, which isn't one",
            state.version
        ));
        return Some(planned);
    }
    if act {
        clear_leftovers(&folder, &state.version);
    }
    let version = folder.join(&state.version);
    let text = match fs::read_to_string(version.join(MANIFEST)) {
        Ok(text) => text,
        Err(e) => {
            planned.outcome =
                Outcome::Failed(format!("its files are missing: {}: {e}", version.display()));
            return Some(planned);
        }
    };
    match Manifest::parse(&text) {
        Ok(manifest) if manifest.id() != id || manifest.version().to_string() != state.version => {
            planned.outcome = Outcome::Failed(format!(
                "its folder holds {} {}, not {id} {}",
                manifest.id(),
                manifest.version(),
                state.version
            ));
        }
        Ok(manifest) => {
            let missing = (manifest.code.paths().into_iter())
                .map(|path| names::local(&version, path))
                .find(|path| !path.is_file());
            if let Some(path) = missing {
                planned.outcome = Outcome::Failed(format!(
                    "its files are missing: {} isn't there",
                    path.display()
                ));
            } else if !state.enabled {
                planned.outcome = Outcome::Disabled;
            }
            planned.manifest = Some(manifest);
        }
        Err(refusal) => {
            planned.outcome = Outcome::Refused {
                by: Some(refusal.guard),
                why: refusal.reason,
            };
        }
    }
    Some(planned)
}

/// Everything in an extension's folder but its state and its version's folder: older
/// versions, a package half-unpacked, a state half-written. What can't be removed is left for
/// the next start, and said.
fn clear_leftovers(folder: &Path, version: &str) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!("{} can't be read: {e}", folder.display());
            return;
        }
    };
    let keep = [names::fold(STATE), names::fold(version)];
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep.contains(&names::fold(&name)) {
            continue;
        }
        let path = entry.path();
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(e) = removed {
            tracing::warn!(
                "{}, left by a failure, can't be removed: {e}",
                path.display()
            );
        }
    }
}
