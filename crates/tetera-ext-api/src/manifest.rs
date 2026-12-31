//! A package's manifest: who the extension is, what it provides, and what it asks the host
//! for (Tetera's ADR-0025, ported).
//!
//! The types are serde's, in no format of their own: a package's `manifest.toml` holds them
//! as its `[extension]` table, and tests read them from JSON. A manifest is read in two
//! steps, as [`Manifest::from_json`] does: its `extension_api` range first, then the rest. So
//! a manifest written for a newer API, with fields this one lacks, is refused by its range,
//! naming both versions, rather than for a field this Tetera doesn't know.
//!
//! **What the extension's code is** is the host's to read, as loading it is
//! (`tetera-ext-host`, ADR-0028): one more table, beside `[extension]`, names it.
//!
//! | Table | Field | What it is |
//! |---|---|---|
//! | `[rust]` | `library` | The library's path in the package, `/`-separated: a DLL for Windows on x86-64, built against ABI 1 with `tetera-ext-sdk` (ADR-0029) |
//! | `[python]` | `entry` | The module the worker imports, by its dotted name (ADR-0030) |
//! | `[python]` | `requires_python` | The Python versions it runs on, as `pyproject.toml` writes them: shown, and given to uv |
//!
//! A manifest has one of the two tables, never both, and no other; a Python extension's
//! package has its `pyproject.toml` and `uv.lock` beside it. An extension of one node, in
//! Rust:
//!
//! ```toml
//! [extension]
//! id = "org.example.invert"
//! name = "Invert"
//! publisher = "Example"
//! version = "1.2.3"
//! license = "MIT"
//! description = "Inverts an image's samples."
//! extension_api = "^1.1"
//! permissions = ["gpu"]
//!
//! [extension.provides]
//! nodes = ["example.invert"]
//!
//! [rust]
//! library = "lib/invert.dll"
//! ```

use crate::devices;
use crate::extension::{About, check_id};
use crate::panels;
use crate::version;
use schemars::JsonSchema;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use tetera_core::{Error, Result};

/// A package's manifest, its `[extension]` table: the code's table beside it is the host's
/// ([the module](self)). A 1.x may add a field, which a manifest gives only once it asks
/// for that 1.x: so the manifest is read, never built whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Manifest {
    /// Its ID, reverse DNS in lower case, as `org.example.invert`
    /// ([`check_id`]).
    pub id: String,
    /// Its name, for people.
    pub name: String,
    /// Who publishes it.
    pub publisher: String,
    /// Its version.
    #[schemars(with = "String")]
    pub version: Version,
    /// Its licence, an SPDX expression: shown, not checked, as an extension's licence is its
    /// author's.
    pub license: String,
    /// What it does.
    pub description: String,
    /// The versions of the extension API it works with.
    #[schemars(with = "String")]
    pub extension_api: VersionReq,
    /// What it provides, by ID.
    #[serde(default)]
    pub provides: Provides,
    /// What the host lends it beyond its inputs, and only if named here.
    #[serde(default)]
    pub permissions: Vec<Permission>,
}

/// What an extension provides, each by its ID, as it registers it. A 1.x may add a kind of
/// thing, so it is made by [`Default`] and filled in, never built whole.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Provides {
    /// Device providers, by kind, as `sim-camera`.
    #[serde(default)]
    pub devices: Vec<String>,
    /// Nodes, by ID, as `example.invert`.
    #[serde(default)]
    pub nodes: Vec<String>,
    /// Workflows, by ID, as `spiral_scan`.
    #[serde(default)]
    pub workflows: Vec<String>,
    /// Panels, by ID, as `example.settings`.
    #[serde(default)]
    pub panels: Vec<String>,
    /// Card types, by name, as `example.spiral`.
    #[serde(default)]
    pub card_types: Vec<String>,
}

impl Provides {
    /// Whether it provides nothing at all.
    pub fn is_empty(&self) -> bool {
        self.lists().iter().all(|(_, ids)| ids.is_empty())
    }

    /// Each list, with what it lists.
    fn lists(&self) -> [(&'static str, &Vec<String>); 5] {
        [
            ("device", &self.devices),
            ("node", &self.nodes),
            ("workflow", &self.workflows),
            ("panel", &self.panels),
            ("card type", &self.card_types),
        ]
    }

    /// Everything wrong with it: an ID that isn't one of its kind, one given twice, or
    /// nothing at all.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (what, ids) in self.lists() {
            let mut seen = BTreeSet::new();
            for id in ids {
                let checked = match what {
                    "device" => devices::check_kind(id),
                    "node" => crate::nodes::check_id(id),
                    "workflow" => tetera_workflow_api::descriptor::check_id(id),
                    "panel" => panels::check_id(id),
                    _ => crate::cards::check_name(id),
                };
                if let Err(e) = checked {
                    out.push(format!("provides: {}", e.message()));
                }
                if !seen.insert(id) {
                    out.push(format!("provides: the {what} `{id}` twice"));
                }
            }
        }
        if self.is_empty() {
            out.push("provides: nothing: no device, node, workflow, panel or card type".to_owned());
        }
        out
    }
}

/// What the host lends an extension that names it: a 1.x may lend more.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Permission {
    /// The host's GPU: its context, its streams and a share of its memory.
    Gpu,
    /// The instrument: the stage, the camera, the lights and the objective.
    Instrument,
}

impl Permission {
    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Permission::Gpu => "gpu",
            Permission::Instrument => "instrument",
        }
    }
}

/// The first step: the ID and the range alone, every other field let through.
#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    id: Option<String>,
    extension_api: Option<String>,
}

fn bad(why: impl Into<String>) -> Error {
    Error::invalid_argument(format!("the manifest {}", why.into()))
}

impl Manifest {
    /// Reads a manifest from JSON, in two steps: its range first, refused as
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) naming both versions if this
    /// API isn't in it; then every field, none unknown, checked as [`Manifest::check`].
    pub fn from_json(text: &str) -> Result<Self> {
        let head: Head = serde_json::from_str(text).map_err(|e| bad(format!("isn't JSON: {e}")))?;
        let who = head.id.unwrap_or_else(|| "?".to_owned());
        let range = head
            .extension_api
            .ok_or_else(|| bad("names no `extension_api`"))?;
        let range = VersionReq::parse(&range).map_err(|e| {
            bad(format!(
                "gives `extension_api` `{range}`, which isn't a range: {e}"
            ))
        })?;
        version::check(&range)
            .map_err(|e| Error::invalid_argument(format!("extension `{who}`: {}", e.message())))?;
        let manifest: Manifest = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    /// Everything wrong with it, each as `<field>: <why>`: an ID that isn't one, an empty
    /// name, publisher, licence or description, what it provides, and a permission named
    /// twice. Its range is checked apart, by [`version::check`].
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Err(e) = check_id(&self.id) {
            out.push(format!("id: {}", e.message()));
        }
        for (field, value) in [
            ("name", &self.name),
            ("publisher", &self.publisher),
            ("license", &self.license),
            ("description", &self.description),
        ] {
            if value.trim().is_empty() {
                out.push(format!("{field}: it is empty"));
            }
        }
        out.extend(self.provides.problems());
        let mut seen = BTreeSet::new();
        for permission in &self.permissions {
            if !seen.insert(permission) {
                out.push(format!(
                    "permissions: `{}` is named twice",
                    permission.name()
                ));
            }
        }
        out
    }

    /// Refuses it, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), if it has any
    /// problem: the error names every one, joined by `; `.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(bad(format!(
            "of `{}` has {} problem{}: {}",
            self.id,
            problems.len(),
            if problems.len() == 1 { "" } else { "s" },
            problems.join("; ")
        )))
    }

    /// Who it says the extension is.
    pub fn about(&self) -> About {
        About::new(self.id.clone(), self.name.clone(), self.version.clone())
            .needs(self.extension_api.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_core::ErrorKind;

    fn invert() -> serde_json::Value {
        json!({
            "id": "org.example.invert",
            "name": "Invert",
            "publisher": "Example",
            "version": "0.2.0",
            "license": "MIT",
            "description": "Inverts an image.",
            "extension_api": "^1.0",
            "provides": {"nodes": ["example.invert"], "workflows": ["spiral_scan"]},
            "permissions": ["gpu"]
        })
    }

    #[test]
    fn a_whole_manifest_reads_and_round_trips() {
        let manifest = Manifest::from_json(&invert().to_string()).unwrap();
        assert_eq!(manifest.version, Version::new(0, 2, 0));
        assert_eq!(manifest.permissions, [Permission::Gpu]);
        assert_eq!(manifest.about().id, "org.example.invert");
        manifest.about().check().unwrap();
        let back = serde_json::to_string(&manifest).unwrap();
        assert_eq!(Manifest::from_json(&back).unwrap(), manifest);
    }

    #[test]
    fn a_manifest_for_another_api_is_refused_by_its_range_before_its_fields() {
        let mut newer = invert();
        newer["extension_api"] = json!("^2.0");
        newer["code"] = json!({"rust": {"library": "invert.dll"}});
        let e = Manifest::from_json(&newer.to_string()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            e.message(),
            "extension `org.example.invert`: it needs the extension API ^2.0, and this \
             Tetera offers 1.1.0"
        );

        let mut alpha = invert();
        alpha["extension_api"] = json!("^1.0.0-alpha.2");
        let e = Manifest::from_json(&alpha.to_string()).unwrap_err();
        assert_eq!(
            e.message(),
            "extension `org.example.invert`: it needs the extension API ^1.0.0-alpha.2, and \
             this Tetera offers 1.1.0: it is built for a prerelease, and must be built again \
             for ^1.1"
        );

        let mut unknown = invert();
        unknown["code"] = json!({"rust": {"library": "invert.dll"}});
        let e = Manifest::from_json(&unknown.to_string()).unwrap_err();
        assert!(e.message().contains("unknown field `code`"), "{e}");

        let mut none = invert();
        none.as_object_mut().unwrap().remove("extension_api");
        let e = Manifest::from_json(&none.to_string()).unwrap_err();
        assert_eq!(e.message(), "the manifest names no `extension_api`");
    }

    #[test]
    fn a_manifest_may_not_provide_a_card_type_with_a_standard_types_name() {
        let mut standard = invert();
        standard["provides"] = json!({"card_types": ["example.scan", "scan"]});
        let manifest: Manifest = serde_json::from_value(standard).unwrap();
        assert_eq!(
            manifest.problems(),
            [
                "provides: `scan` is a standard card type's name, which no registered type may \
                 have: name it for its extension, as `example.scan`"
            ]
        );
    }

    #[test]
    fn every_problem_is_named_at_once() {
        let mut bad = invert();
        bad["id"] = json!("Invert");
        bad["publisher"] = json!(" ");
        bad["provides"] = json!({
            "nodes": ["invert", "example.invert", "example.invert"],
            "workflows": ["Spiral"],
            "devices": ["Sim Camera"],
            "card_types": ["9cards"]
        });
        bad["permissions"] = json!(["gpu", "instrument", "gpu"]);
        let manifest: Manifest = serde_json::from_value(bad).unwrap();
        let e = manifest.check().unwrap_err();
        let message = e.message();
        for part in [
            "the manifest of `Invert` has 8 problems: ",
            "id: `Invert` isn't an extension's ID",
            "publisher: it is empty",
            "provides: the node `example.invert` twice",
            "provides: node `invert`",
            "provides: `Spiral` isn't a workflow's ID",
            "provides: `Sim Camera` isn't a device's kind",
            "provides: `9cards` isn't a card type's name",
            "permissions: `gpu` is named twice",
        ] {
            assert!(message.contains(part), "{part:?} in {message}");
        }
        let empty = Manifest {
            provides: Provides::default(),
            ..Manifest::from_json(&invert().to_string()).unwrap()
        };
        assert_eq!(
            empty.problems(),
            ["provides: nothing: no device, node, workflow, panel or card type"]
        );
    }
}
