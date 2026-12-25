//! A package's manifest, `manifest.toml` at its root (ADR-0028).
//!
//! Its `[extension]` table is the extension API's [`Manifest`](tetera_ext_api::Manifest), as
//! that names its fields; beside it, a `[rust]` table names the extension's library, or a
//! `[python]` table its module:
//!
//! ```toml
//! [extension]
//! id = "org.example.invert"
//! name = "Invert"
//! publisher = "Example"
//! version = "1.2.3"
//! license = "MIT"
//! description = "Inverts an image's samples."
//! extension_api = "^1.0.0-alpha.2"
//!
//! [extension.provides]
//! nodes = ["example.invert"]
//!
//! [rust]
//! library = "lib/invert.dll"
//! ```
//!
//! It is read in two steps, as the API's `Manifest::from_json` reads JSON: its
//! `extension_api` range first, then every table and field. A manifest written for a newer
//! API, with fields this one lacks, is refused by its range, naming both versions, rather than
//! for a field this Tetera doesn't know.

use crate::names::{self, MAX_PART};
use crate::refusal::{Guard, Refusal};
use serde::Deserialize;
use tetera_ext_api::About;
use tetera_ext_api::semver::{Version, VersionReq};
use tetera_ext_api::version;

/// A manifest, read and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// Who the extension is, what it provides and what it asks for: the API's own, from the
    /// `[extension]` table.
    pub extension: tetera_ext_api::Manifest,
    /// Its code, from the `[rust]` or the `[python]` table.
    pub code: Code,
}

/// The language an extension is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A library loaded into the server (P2.10).
    Rust,
    /// A module run by a worker process (P2.11b).
    Python,
}

impl Kind {
    /// Its name, as its table's: `rust` or `python`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Rust => "rust",
            Kind::Python => "python",
        }
    }
}

/// An extension's code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Code {
    /// A Rust library, a DLL for Windows on x86-64.
    Rust {
        /// The library's path in the package, `/`-separated.
        library: String,
    },
    /// A Python module, in an environment uv makes from the package's `pyproject.toml` and
    /// `uv.lock`.
    Python {
        /// The module the worker imports, by its dotted name.
        entry: String,
        /// The Python versions it runs on, as `pyproject.toml` writes them: shown, and given
        /// to uv.
        requires_python: String,
    },
}

/// The files a Python extension's package has at its root, beside its manifest.
pub const PYTHON_FILES: [&str; 2] = ["pyproject.toml", "uv.lock"];

impl Code {
    /// Its language.
    pub fn kind(&self) -> Kind {
        match self {
            Code::Rust { .. } => Kind::Rust,
            Code::Python { .. } => Kind::Python,
        }
    }

    /// The files it needs in the package.
    pub fn paths(&self) -> Vec<&str> {
        match self {
            Code::Rust { library } => vec![library.as_str()],
            Code::Python { .. } => PYTHON_FILES.to_vec(),
        }
    }
}

/// The second step: every table, and none unknown.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Whole {
    extension: tetera_ext_api::Manifest,
    rust: Option<RustTable>,
    python: Option<PythonTable>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RustTable {
    library: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PythonTable {
    entry: String,
    requires_python: String,
}

fn bad(why: impl Into<String>) -> Refusal {
    Refusal::new(Guard::Manifest, format!("the manifest {}", why.into()))
}

/// Where in `text` a TOML error is, by its line.
fn at(text: &str, e: &toml::de::Error) -> String {
    match e.span() {
        Some(span) => {
            let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
            format!(", at line {line}")
        }
        None => String::new(),
    }
}

impl Manifest {
    /// Reads a manifest's text, checked against this Tetera's extension API: refused by
    /// [`Guard::Api`] if its range excludes it, by [`Guard::Manifest`] if it isn't sound, or by
    /// the guard a name it gives breaks.
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        Self::parse_for(text, &version::version())
    }

    /// The same, checked against the extension API `api`.
    pub(crate) fn parse_for(text: &str, api: &Version) -> Result<Self, Refusal> {
        let table: toml::Table = toml::from_str(text)
            .map_err(|e| bad(format!("isn't TOML{}: {}", at(text, &e), e.message())))?;
        let Some(extension) = table.get("extension").and_then(toml::Value::as_table) else {
            return Err(bad("has no `[extension]` table"));
        };
        let who = extension
            .get("id")
            .and_then(toml::Value::as_str)
            .unwrap_or("?");
        let Some(range) = extension.get("extension_api") else {
            return Err(bad("names no `extension_api`"));
        };
        let Some(range) = range.as_str() else {
            return Err(bad("gives `extension_api` as other than text"));
        };
        let range = VersionReq::parse(range).map_err(|e| {
            bad(format!(
                "gives `extension_api` `{range}`, which isn't a range: {e}"
            ))
        })?;
        if !range.matches(api) {
            return Err(Refusal::new(
                Guard::Api,
                format!(
                    "extension `{who}`: it needs the extension API {range}, and this Tetera \
                     offers {api}"
                ),
            ));
        }
        let whole: Whole = toml::from_str(text)
            .map_err(|e| bad(format!("is wrong{}: {}", at(text, &e), e.message())))?;
        let extension = whole.extension;
        extension
            .check()
            .map_err(|e| Refusal::new(Guard::Manifest, e.message()))?;
        names::check_id(&extension.id)?;
        let version = extension.version.to_string();
        if version.len() > MAX_PART {
            return Err(bad(format!(
                "gives a version of {} characters, more than Windows' {MAX_PART} for its folder",
                version.len()
            )));
        }
        let code = match (whole.rust, whole.python) {
            (Some(rust), None) => Code::Rust {
                library: library(&rust.library)?,
            },
            (None, Some(python)) => {
                if python.requires_python.trim().is_empty() {
                    return Err(bad("gives `requires_python` empty"));
                }
                if !python.entry.split('.').all(identifier) {
                    return Err(bad(format!(
                        "gives the entry `{}`, which isn't a module's dotted name",
                        python.entry
                    )));
                }
                Code::Python {
                    entry: python.entry,
                    requires_python: python.requires_python,
                }
            }
            (None, None) => return Err(bad("names no code: a `[rust]` or a `[python]` table")),
            (Some(_), Some(_)) => {
                return Err(bad(
                    "has both a `[rust]` and a `[python]` table: an extension's code is one or \
                     the other",
                ));
            }
        };
        Ok(Self { extension, code })
    }

    /// The extension's ID.
    pub fn id(&self) -> &str {
        &self.extension.id
    }

    /// Its version.
    pub fn version(&self) -> &Version {
        &self.extension.version
    }

    /// Who it says the extension is: what its loader is given, and what the registrar checks
    /// the extension it loads against.
    pub fn about(&self) -> About {
        self.extension.about()
    }

    /// The range of the extension API it works with.
    pub fn extension_api(&self) -> &VersionReq {
        &self.extension.extension_api
    }
}

/// The library's path, as a name in the package is checked, and a `.dll`.
fn library(raw: &str) -> Result<String, Refusal> {
    let library = names::check(raw)
        .map_err(|r| Refusal::new(r.guard, format!("the manifest's library: {}", r.reason)))?;
    let file = library.rsplit('/').next().unwrap_or(&library);
    let dll = file
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("dll"));
    if !dll {
        return Err(bad(format!(
            "gives the library `{raw}`, which isn't a `.dll`"
        )));
    }
    Ok(library)
}

/// A Python identifier, in ASCII.
fn identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
