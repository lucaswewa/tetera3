//! The packages installed, as the `extensions` Thing serves them (P2.14): P2.09's plans,
//! states and manifests, as values a client reads, and why a restart is needed, in words.
//!
//! Ported from Tetera's `crates/tetera-api/src/extensions.rs` (its views of the plan, the
//! state and the manifest) and `settings.rs` (a pending change as a reason to restart),
//! adapted to P2.09's host: a package may be refused, by one of its guards or by its loader,
//! as well as fail; its manifest is the extension API's, with its code's table beside it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::Result;
use tetera_ext_host::{Code, Extensions, Manifest, Outcome, Pending, Planned, Side, State};

/// What a start does with a package, or, in this start's plan, what came of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// It loads; in this start's plan, it was loaded.
    Load,
    /// It is disabled: no start loads it until it is enabled.
    Disabled,
    /// Its removal was asked: the start removes it, and its files.
    Removed,
    /// Its package, its loader or the registrar refused it: `guard` names the package's
    /// guard if one did, and `why` says why.
    Refused,
    /// It failed: its files are missing, its state can't be read, or its removal or its
    /// loader failed. `why` says why.
    Failed,
}

/// A package at a start: its version, what the start does with it, and why it can't load,
/// if it can't.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AtStart {
    /// Its version, as its state names it: empty if its state can't be read.
    pub version: String,
    /// What the start does with it.
    pub does: Does,
    /// The package's guard that refused it, if one did, by its name: `api`, `platform`, ….
    pub guard: Option<String>,
    /// Why it was refused or failed, if it was.
    pub why: Option<String>,
}

impl AtStart {
    /// The package at `version`, as `outcome` says.
    pub(crate) fn of(version: &str, outcome: &Outcome) -> Self {
        let (does, guard, why) = match outcome {
            Outcome::Load => (Does::Load, None, None),
            Outcome::Disabled => (Does::Disabled, None, None),
            Outcome::Removed => (Does::Removed, None, None),
            Outcome::Refused { by, why } => (
                Does::Refused,
                by.map(|guard| guard.name().to_owned()),
                Some(why.clone()),
            ),
            Outcome::Failed(why) => (Does::Failed, None, Some(why.clone())),
        };
        Self {
            version: version.to_owned(),
            does,
            guard,
            why,
        }
    }

    /// A package as a plan has it.
    pub(crate) fn planned(planned: &Planned) -> Self {
        Self::of(planned.version(), &planned.outcome)
    }
}

/// A package's state: the version installed, the package it came from, and what the next
/// start does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StateView {
    /// The version installed: the one the next start loads.
    pub version: String,
    /// The SHA-256 of the package it came from, in hex: the package's identity.
    pub sha256: String,
    /// Whether a start loads it.
    pub enabled: bool,
    /// Whether the next start removes it.
    pub remove: bool,
}

impl From<State> for StateView {
    fn from(state: State) -> Self {
        Self {
            version: state.version,
            sha256: state.sha256,
            enabled: state.enabled,
            remove: state.remove,
        }
    }
}

/// A Rust extension's code, as its manifest's `[rust]` table names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RustCode {
    /// Its library's path in the package, `/`-separated: a DLL, loaded into the server.
    pub library: String,
}

/// A Python extension's code, as its manifest's `[python]` table names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PythonCode {
    /// The module its worker imports, by its dotted name.
    pub entry: String,
    /// The Python versions it runs on, as its `pyproject.toml` writes them.
    pub requires_python: String,
}

/// What a package's manifest says, its tables as `manifest.toml` has them: `extension`, and
/// one of `rust` and `python`, which says what the code is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManifestView {
    /// Who the extension is, what it provides and what it asks the host for: the extension
    /// API's manifest, its fields as the `[extension]` table names them.
    pub extension: tetera_ext_api::Manifest,
    /// Its code, if it is a Rust library.
    pub rust: Option<RustCode>,
    /// Its code, if it is a Python module.
    pub python: Option<PythonCode>,
}

impl From<&Manifest> for ManifestView {
    fn from(manifest: &Manifest) -> Self {
        let (rust, python) = match &manifest.code {
            Code::Rust { library } => (
                Some(RustCode {
                    library: library.clone(),
                }),
                None,
            ),
            Code::Python {
                entry,
                requires_python,
            } => (
                None,
                Some(PythonCode {
                    entry: entry.clone(),
                    requires_python: requires_python.clone(),
                }),
            ),
        };
        Self {
            extension: manifest.extension.clone(),
            rust,
            python,
        }
    }
}

/// A package installed, as the next start will find it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Installed {
    /// Its extension's ID, as `org.example.invert`.
    pub id: String,
    /// Its state: none if it can't be read.
    pub state: Option<StateView>,
    /// What its manifest says, if it was read: a start doesn't read the manifest of a
    /// package whose removal is asked, or of one whose state can't be read.
    pub manifest: Option<ManifestView>,
    /// What the next start will do with it.
    pub next: AtStart,
}

impl From<&Planned> for Installed {
    fn from(planned: &Planned) -> Self {
        Self {
            id: planned.id.clone(),
            state: planned.state.clone().map(StateView::from),
            manifest: planned.manifest.as_ref().map(ManifestView::from),
            next: AtStart::planned(planned),
        }
    }
}

/// A package in this start's load plan, and what came of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InPlan {
    /// Its extension's ID.
    pub id: String,
    /// Its version, as its state named it: empty if its state couldn't be read.
    pub version: String,
    /// What this start did with it: `load` for one it loaded.
    pub does: Does,
    /// The package's guard that refused it, if one did.
    pub guard: Option<String>,
    /// Why it was refused or failed, if it was.
    pub why: Option<String>,
}

impl From<&Planned> for InPlan {
    fn from(planned: &Planned) -> Self {
        let AtStart {
            version,
            does,
            guard,
            why,
        } = AtStart::planned(planned);
        Self {
            id: planned.id.clone(),
            version,
            does,
            guard,
            why,
        }
    }
}

/// A package whose next start differs from this one's: a restart is needed for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Waiting {
    /// Its extension's ID.
    pub id: String,
    /// What this start did with it, or none if it wasn't installed at this start.
    pub now: Option<AtStart>,
    /// What the next start will do with it, or none if it will be gone.
    pub next: Option<AtStart>,
}

/// Why a restart is needed: a package whose next start differs from this one's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Restart {
    /// The package's extension ID.
    pub extension: String,
    /// What the next start will do, in words: "org.example.invert 1.2.3 is installed: it
    /// loads at the next start."
    pub why: String,
}

/// Each package installed, as the next start will find it.
pub(crate) fn installed(extensions: &Extensions) -> Result<Vec<Installed>> {
    let next = extensions.next()?;
    Ok(next.extensions.iter().map(Installed::from).collect())
}

/// This start's load plan, with what came of each package it loaded.
pub(crate) fn plan(extensions: &Extensions) -> Vec<InPlan> {
    (extensions.plan().extensions.iter())
        .map(InPlan::from)
        .collect()
}

/// The packages whose next start differs from this one's. Whether one differs is P2.09's to
/// say, from the plan as this start made it; what this start did with it is what came of it,
/// as [`plan`] says, so that a package its loader refused is said to be refused.
pub(crate) fn pending(extensions: &Extensions) -> Result<Vec<Waiting>> {
    let now = extensions.plan();
    Ok((extensions.pending()?.iter())
        .map(|pending| {
            let came = now.get(&pending.id).map(|planned| &planned.outcome);
            Waiting {
                id: pending.id.clone(),
                now: (pending.now.as_ref())
                    .map(|(version, planned)| AtStart::of(version, came.unwrap_or(planned))),
                next: (pending.next.as_ref()).map(|(version, does)| AtStart::of(version, does)),
            }
        })
        .collect())
}

/// Why a restart is needed: a reason for each package whose next start differs from this
/// one's.
pub(crate) fn restart_needed(extensions: &Extensions) -> Result<Vec<Restart>> {
    Ok(extensions.pending()?.iter().map(restart).collect())
}

/// What a start does with a package, in words, and why, if it can't load it.
fn does(outcome: &Outcome) -> (String, Option<&str>) {
    match outcome {
        Outcome::Load => ("loads".to_owned(), None),
        Outcome::Disabled => ("is disabled".to_owned(), None),
        Outcome::Removed => ("is removed".to_owned(), None),
        Outcome::Refused {
            by: Some(guard),
            why,
        } => (format!("is refused by its {guard} guard"), Some(why)),
        Outcome::Refused { by: None, why } => ("is refused".to_owned(), Some(why)),
        Outcome::Failed(why) => ("fails".to_owned(), Some(why)),
    }
}

/// A package's change that waits for the next start, as a reason to restart.
pub(crate) fn restart(pending: &Pending) -> Restart {
    let id = &pending.id;
    let side = |side: &Side| {
        side.as_ref()
            .map(|(version, outcome)| (version.clone(), outcome.clone()))
    };
    let why = match (side(&pending.now), side(&pending.next)) {
        (_, None) => format!("{id} is gone at the next start."),
        (now, Some((version, outcome))) => {
            let (verb, why) = does(&outcome);
            let lead = match now {
                None => format!("{id} {version} is installed: it"),
                Some((was, _)) if was != version => format!("{id} {version} replaces {was}: it"),
                Some(_) => id.clone(),
            };
            match why {
                Some(why) => format!(
                    "{lead} {verb} at the next start: {}.",
                    why.trim_end_matches('.')
                ),
                None => format!("{lead} {verb} at the next start."),
            }
        }
    };
    Restart {
        extension: id.clone(),
        why,
    }
}
