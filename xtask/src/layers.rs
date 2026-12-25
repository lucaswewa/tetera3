//! The layer check (plan §4.1, ADR-0004).
//!
//! Each crate has a layer in `xtask/layers.toml`. A crate may depend only on crates in lower
//! layers, and within its own layer only along the edges the table allows. Dev-dependencies
//! are exempt, as tests may use anything. The same check keeps restricted dependencies such
//! as teta-wot to the crates allowed them, makes every crate take the workspace's lints
//! unless it may write unsafe code, and names each crate's folder after it.
//!
//! A crate under `extensions/`, in `extensions/<group>/<crate>`, is an extension: it depends
//! on `tetera-ext-api`, which re-exports what it needs, and on `tetera-ext-sdk` too if it is
//! built as a library the server loads (ADR-0013, ADR-0015, P2.10). It needs no row in the
//! table, as those two say where it stands. Its dev-dependencies are exempt here too. The
//! workspace's members are `extensions/*/ext-*`, so that a Python extension,
//! `extensions/<group>/py-<name>`, sits beside the Rust ones; a folder there that is neither
//! would be left out unseen, and fails the check.

use crate::{Findings, glob, workspace};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

const TABLE: &str = "xtask/layers.toml";

/// The crate every extension depends on.
const EXTENSION_API: &str = "tetera-ext-api";

/// The crate an extension built as a library depends on too, for its export glue (P2.10).
const EXTENSION_SDK: &str = "tetera-ext-sdk";

/// The prefixes of an extension's folder: a Rust extension's, which the workspace's members
/// take, and a Python one's, which has no `Cargo.toml`.
const EXTENSION_FOLDERS: [&str; 2] = ["ext-", "py-"];

const LAYERS: [&str; 7] = [
    "core",
    "contracts",
    "implementations and devices",
    "providers and the extension host",
    "Things",
    "the server",
    "tools",
];

/// The layer table, `xtask/layers.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    crates: BTreeMap<String, usize>,
    #[serde(default)]
    allow: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    restricted: BTreeMap<String, Vec<String>>,
    #[serde(default, rename = "unsafe-code")]
    unsafe_code: Vec<String>,
}

impl Table {
    /// Reads the table's text.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| format!("{TABLE}: {e}"))
    }

    /// Problems in the table itself.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, &layer) in &self.crates {
            if layer >= LAYERS.len() {
                problems.push(format!(
                    "{TABLE}: `{name}` is in layer {layer}, but the layers go from 0 to {}",
                    LAYERS.len() - 1
                ));
            }
        }
        for (from, tos) in &self.allow {
            for to in tos {
                match (self.crates.get(from), self.crates.get(to)) {
                    (Some(a), Some(b)) if a == b => {}
                    (Some(_), Some(_)) => problems.push(format!(
                        "{TABLE}: [allow] has `{from}` → `{to}`, which joins two layers; \
                         [allow] is for edges within one"
                    )),
                    _ => problems.push(format!(
                        "{TABLE}: [allow] has `{from}` → `{to}`, which names a crate with no row"
                    )),
                }
            }
        }
        for name in &self.unsafe_code {
            if !self.crates.contains_key(name) {
                problems.push(format!(
                    "{TABLE}: `{name}` is under unsafe-code but has no row"
                ));
            }
        }
        problems
    }

    fn allows(&self, from: &str, to: &str) -> bool {
        self.allow
            .get(from)
            .is_some_and(|tos| tos.iter().any(|t| t == to))
    }
}

/// What the check needs from a crate's `Cargo.toml`.
#[derive(Debug)]
pub struct Manifest {
    dir: String,
    name: String,
    deps: Vec<Dep>,
    workspace_lints: bool,
}

#[derive(Debug)]
struct Dep {
    /// The package depended on, through any renaming.
    name: String,
    dev: bool,
}

/// Reads a member's `Cargo.toml`, found in `dir`.
pub fn parse_manifest(dir: &str, text: &str) -> Result<Manifest, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("{dir}/Cargo.toml: {e}"))?;
    let name = table
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .ok_or_else(|| format!("{dir}/Cargo.toml has no package name"))?
        .to_string();
    let mut deps = Vec::new();
    collect(&table, &mut deps);
    if let Some(targets) = table.get("target").and_then(|t| t.as_table()) {
        for target in targets.values().filter_map(|t| t.as_table()) {
            collect(target, &mut deps);
        }
    }
    let workspace_lints = table
        .get("lints")
        .and_then(|l| l.get("workspace"))
        .and_then(|w| w.as_bool())
        == Some(true);
    Ok(Manifest {
        dir: dir.to_string(),
        name,
        deps,
        workspace_lints,
    })
}

fn collect(table: &toml::Table, deps: &mut Vec<Dep>) {
    let sections = [
        ("dependencies", false),
        ("build-dependencies", false),
        ("dev-dependencies", true),
    ];
    for (section, dev) in sections {
        let Some(entries) = table.get(section).and_then(|s| s.as_table()) else {
            continue;
        };
        for (key, spec) in entries {
            let name = spec.get("package").and_then(|p| p.as_str()).unwrap_or(key);
            deps.push(Dep {
                name: name.to_string(),
                dev,
            });
        }
    }
}

/// The problems in `manifests`, by `table`'s rules.
pub fn check(manifests: &[Manifest], table: &Table) -> Vec<String> {
    let mut problems = Vec::new();
    for m in manifests {
        if let Some(folder) = m.dir.strip_prefix("crates/")
            && folder != m.name
        {
            problems.push(format!(
                "{}: the folder is `{folder}` but the crate is `{}`; name the folder after the crate",
                m.dir, m.name
            ));
        }
        if !m.workspace_lints && !table.unsafe_code.contains(&m.name) {
            problems.push(format!(
                "{}: `{}` must take the workspace's lints, with `[lints] workspace = true`; \
                 only the crates under unsafe-code in {TABLE} set their own",
                m.dir, m.name
            ));
        }
        if let Some(inside) = m.dir.strip_prefix("extensions/") {
            // What an extension may depend on says where it stands: no row, no layer.
            problems.extend(extension(m, inside));
            continue;
        }
        let Some(&layer) = table.crates.get(&m.name) else {
            problems.push(format!(
                "{}: `{}` has no row in {TABLE}; give it a layer there",
                m.dir, m.name
            ));
            continue;
        };
        for dep in m.deps.iter().filter(|d| !d.dev) {
            if let Some(&theirs) = table.crates.get(&dep.name) {
                if theirs > layer {
                    problems.push(format!(
                        "{}: `{}` ({}) depends on `{}` ({}), a higher layer",
                        m.dir,
                        m.name,
                        describe(layer),
                        dep.name,
                        describe(theirs)
                    ));
                } else if theirs == layer && !table.allows(&m.name, &dep.name) {
                    problems.push(format!(
                        "{}: `{}` depends on `{}`, in its own layer ({}), by an edge {TABLE} doesn't allow",
                        m.dir,
                        m.name,
                        dep.name,
                        describe(layer)
                    ));
                }
            }
            if let Some(allowed) = table.restricted.get(&dep.name)
                && !allowed.iter().any(|p| glob::name_matches(p, &m.name))
            {
                problems.push(format!(
                    "{}: `{}` depends on `{}`, which only {} may",
                    m.dir,
                    m.name,
                    dep.name,
                    allowed
                        .iter()
                        .map(|p| format!("`{p}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    problems
}

/// The problems of `m`, an extension in `extensions/<inside>`: its folder is
/// `<group>/<crate>`, and it depends on `tetera-ext-api`, and on `tetera-ext-sdk` if it is
/// built as a library, alone.
fn extension(m: &Manifest, inside: &str) -> Vec<String> {
    let mut problems = Vec::new();
    match inside.split_once('/') {
        Some((_, folder)) if folder == m.name => {}
        _ => problems.push(format!(
            "{}: the crate is `{}`; an extension's folder is `extensions/<group>/{}`",
            m.dir, m.name, m.name
        )),
    }
    let allowed = |d: &&Dep| d.name == EXTENSION_API || d.name == EXTENSION_SDK;
    for dep in m.deps.iter().filter(|d| !d.dev && !allowed(d)) {
        problems.push(format!(
            "{}: `{}` depends on `{}`, but an extension depends on `{EXTENSION_API}` alone, \
             which re-exports the contracts, serde, serde_json, schemars and semver, and on \
             `{EXTENSION_SDK}` too if it is built as a library",
            m.dir, m.name, dep.name
        ));
    }
    problems
}

/// Why `folder`, a folder in `extensions/<group>/`, won't do, if it won't: one that is neither
/// a Rust extension's, `ext-<name>`, nor a Python one's, `py-<name>`, would be left out of the
/// workspace unseen.
fn stray(group: &str, folder: &str) -> Option<String> {
    let named = EXTENSION_FOLDERS
        .iter()
        .any(|p| folder.strip_prefix(p).is_some_and(|rest| !rest.is_empty()));
    (!named).then(|| {
        format!(
            "extensions/{group}/{folder}: an extension's folder is `ext-<name>`, a Rust crate \
             the workspace builds, or `py-<name>`, a Python package; this is neither, so the \
             workspace would leave it out unseen"
        )
    })
}

/// The folders in `extensions/<group>/` on disk that [`stray`] refuses.
fn strays(root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let folders = |dir: &Path| -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = (entries.flatten())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let extensions = root.join("extensions");
    for group in folders(&extensions) {
        for folder in folders(&extensions.join(&group)) {
            problems.extend(stray(&group, &folder));
        }
    }
    problems
}

fn describe(layer: usize) -> String {
    format!("L{layer}, {}", LAYERS.get(layer).copied().unwrap_or("?"))
}

/// Checks the workspace on disk.
pub fn check_workspace(root: &Path) -> Result<Findings, String> {
    let table = Table::parse(&workspace::read(&root.join(TABLE))?)?;
    let manifests = workspace::members(root)?
        .iter()
        .map(|m| parse_manifest(&m.dir, &m.manifest))
        .collect::<Result<Vec<_>, _>>()?;
    let mut problems = table.validate();
    problems.extend(check(&manifests, &table));
    problems.extend(strays(root));
    Ok(Findings::new(
        format!("{} crates", manifests.len()),
        problems,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE_TEXT: &str = r#"
unsafe-code = ["tetera-compute"]

[crates]
tetera-core = 0
tetera-hal = 1
tetera-job-api = 1
tetera-ext-api = 1
tetera-compute = 2
tetera-ext-sdk = 3
tetera-api-core = 4

[allow]
tetera-ext-api = ["tetera-hal"]

[restricted]
teta-wot = ["tetera-api-*"]
"#;

    fn table() -> Table {
        Table::parse(TABLE_TEXT).unwrap()
    }

    /// A crate in `crates/<name>` with the workspace's lints and the given dependency
    /// sections.
    fn member(name: &str, sections: &str) -> Manifest {
        let text =
            format!("[package]\nname = \"{name}\"\n\n{sections}\n\n[lints]\nworkspace = true\n");
        parse_manifest(&format!("crates/{name}"), &text).unwrap()
    }

    fn problems(manifests: &[Manifest]) -> Vec<String> {
        check(manifests, &table())
    }

    /// An extension in `extensions/samples/<name>`, as `member` makes a crate.
    fn extension_member(name: &str, sections: &str) -> Manifest {
        let text =
            format!("[package]\nname = \"{name}\"\n\n{sections}\n\n[lints]\nworkspace = true\n");
        parse_manifest(&format!("extensions/samples/{name}"), &text).unwrap()
    }

    #[test]
    fn a_workspace_that_keeps_the_rules_passes() {
        let manifests = [
            member("tetera-core", ""),
            member("tetera-hal", "[dependencies]\ntetera-core.workspace = true"),
            member(
                "tetera-ext-api",
                "[dependencies]\ntetera-core.workspace = true\ntetera-hal.workspace = true",
            ),
            member(
                "tetera-api-core",
                "[dependencies]\nteta-wot.workspace = true\nserde = \"1\"",
            ),
        ];
        assert_eq!(problems(&manifests), Vec::<String>::new());
        assert_eq!(table().validate(), Vec::<String>::new());
    }

    #[test]
    fn a_dependency_on_a_higher_layer_fails() {
        let found = problems(&[member(
            "tetera-core",
            "[dependencies]\ntetera-hal.workspace = true",
        )]);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains(
            "`tetera-core` (L0, core) depends on `tetera-hal` (L1, contracts), a higher layer"
        ));
    }

    #[test]
    fn a_dependency_within_a_layer_fails_unless_allowed() {
        let found = problems(&[member(
            "tetera-hal",
            "[dependencies]\ntetera-job-api.workspace = true",
        )]);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("in its own layer"));
    }

    #[test]
    fn renamed_build_and_target_dependencies_count() {
        let renamed = member(
            "tetera-core",
            "[dependencies]\nhal = { package = \"tetera-hal\", path = \"../tetera-hal\" }",
        );
        let build = member(
            "tetera-hal",
            "[build-dependencies]\ntetera-compute.workspace = true",
        );
        let target = member(
            "tetera-job-api",
            "[target.'cfg(windows)'.dependencies]\ntetera-api-core.workspace = true",
        );
        let found = problems(&[renamed, build, target]);
        assert_eq!(found.len(), 3, "{found:#?}");
    }

    #[test]
    fn dev_dependencies_may_go_anywhere() {
        let found = problems(&[member(
            "tetera-core",
            "[dev-dependencies]\ntetera-api-core.workspace = true",
        )]);
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn a_crate_with_no_row_fails_but_an_extension_needs_none() {
        let found = problems(&[member("tetera-mystery", "")]);
        assert!(found[0].contains("`tetera-mystery` has no row in xtask/layers.toml"));
        // The test table has no row for any extension.
        let extension = extension_member(
            "ext-mystery",
            "[dependencies]\ntetera-ext-api.workspace = true",
        );
        assert_eq!(problems(&[extension]), Vec::<String>::new());
    }

    #[test]
    fn an_extensions_folder_is_a_rust_crates_or_a_python_packages() {
        for folder in ["ext-invert", "py-threshold"] {
            assert_eq!(stray("samples", folder), None, "{folder}");
        }
        for folder in ["invert", "ext-", "py-", "rs-invert", "Ext-invert"] {
            let found = stray("samples", folder).expect(folder);
            assert!(
                found.starts_with(&format!("extensions/samples/{folder}:")),
                "{found}"
            );
            assert!(found.contains("leave it out unseen"), "{found}");
        }
    }

    #[test]
    fn a_stray_folder_in_extensions_fails_the_workspaces_check() {
        let root = std::env::temp_dir().join(format!("xtask-strays-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("xtask")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"extensions/*/ext-*\"]\n",
        )
        .unwrap();
        std::fs::write(root.join(TABLE), "[crates]\n").unwrap();
        for folder in ["samples/py-threshold", "samples/invert", "lab/Ext-thing"] {
            std::fs::create_dir_all(root.join("extensions").join(folder)).unwrap();
        }
        // A file beside the folders, in a group or above them, is no extension's.
        std::fs::write(root.join("extensions/samples/README.md"), "").unwrap();
        std::fs::write(root.join("extensions/README.md"), "").unwrap();
        let findings = check_workspace(&root);
        let _ = std::fs::remove_dir_all(&root);
        let problems = findings.unwrap().problems;
        let at: Vec<_> = problems
            .iter()
            .map(|p| p.split(':').next().unwrap())
            .collect();
        assert_eq!(
            at,
            ["extensions/lab/Ext-thing", "extensions/samples/invert"],
            "{problems:?}"
        );
    }

    #[test]
    fn a_restricted_dependency_fails_outside_its_crates() {
        let found = problems(&[member(
            "tetera-hal",
            "[dependencies]\nteta-wot.workspace = true",
        )]);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("which only `tetera-api-*` may"));
    }

    #[test]
    fn only_crates_allowed_unsafe_code_set_their_own_lints() {
        let own = "[package]\nname = \"NAME\"\n\n[lints.rust]\nunsafe_code = \"deny\"\n";
        let hal = parse_manifest("crates/tetera-hal", &own.replace("NAME", "tetera-hal")).unwrap();
        let compute = parse_manifest(
            "crates/tetera-compute",
            &own.replace("NAME", "tetera-compute"),
        )
        .unwrap();
        let found = problems(&[hal, compute]);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("`tetera-hal` must take the workspace's lints"));
    }

    #[test]
    fn a_crates_folder_is_named_after_it() {
        let text = "[package]\nname = \"tetera-hal\"\n\n[lints]\nworkspace = true\n";
        let found = problems(&[parse_manifest("crates/hal", text).unwrap()]);
        assert!(found[0].contains("the folder is `hal` but the crate is `tetera-hal`"));
    }

    #[test]
    fn an_extension_depends_on_the_extension_api_alone() {
        let good = extension_member(
            "ext-invert",
            "[dependencies]\ntetera-ext-api.workspace = true\n\n\
             [dev-dependencies]\ntetera-core.workspace = true\nproptest = \"1\"",
        );
        assert_eq!(problems(&[good]), Vec::<String>::new());
        // Built as a library the server loads, it takes the SDK's export glue too (P2.10).
        let library = extension_member(
            "ext-threshold",
            "[dependencies]\ntetera-ext-api.workspace = true\ntetera-ext-sdk.workspace = true",
        );
        assert_eq!(problems(&[library]), Vec::<String>::new());
        let bad = extension_member(
            "ext-invert",
            "[dependencies]\ntetera-ext-api.workspace = true\ntetera-core.workspace = true\n\
             serde = \"1\"\n\n[build-dependencies]\ncc = \"1\"",
        );
        let found = problems(&[bad]);
        assert_eq!(found.len(), 3, "{found:#?}");
        for dep in ["tetera-core", "serde", "cc"] {
            let said = format!(
                "`ext-invert` depends on `{dep}`, but an extension depends on `tetera-ext-api` alone"
            );
            assert!(found.iter().any(|p| p.contains(&said)), "{dep}: {found:#?}");
        }
    }

    #[test]
    fn an_extensions_folder_is_in_a_group_and_named_after_it() {
        let text = "[package]\nname = \"ext-invert\"\n\n[dependencies]\n\
                    tetera-ext-api.workspace = true\n\n[lints]\nworkspace = true\n";
        let good = parse_manifest("extensions/samples/ext-invert", text).unwrap();
        assert_eq!(problems(&[good]), Vec::<String>::new());
        for dir in [
            "extensions/ext-invert",
            "extensions/samples/invert",
            "extensions/samples/more/ext-invert",
        ] {
            let found = problems(&[parse_manifest(dir, text).unwrap()]);
            assert_eq!(found.len(), 1, "{dir}: {found:#?}");
            let said = "an extension's folder is `extensions/<group>/ext-invert`";
            assert!(found[0].contains(said), "{dir}: {found:#?}");
        }
    }

    #[test]
    fn the_table_is_checked_too() {
        let bad = Table::parse(
            "unsafe-code = [\"tetera-gone\"]\n[crates]\na = 0\nb = 1\nc = 9\n[allow]\na = [\"b\", \"z\"]\n",
        )
        .unwrap();
        let found = bad.validate();
        assert_eq!(found.len(), 4, "{found:#?}");
    }

    #[test]
    fn the_real_table_reads_and_holds_together() {
        let real = Table::parse(include_str!("../layers.toml")).unwrap();
        assert_eq!(real.validate(), Vec::<String>::new());
        assert_eq!(real.crates.get("tetera-core"), Some(&0));
        assert_eq!(real.crates.get("tetera-server"), Some(&5));
        // Extensions need no row; M2's crates have theirs (P2.00).
        assert_eq!(real.crates.get("ext-invert"), None);
        assert_eq!(real.crates.get("tetera-ext-sdk"), Some(&3));
        assert_eq!(real.crates.get("tetera-api-ext"), Some(&4));
        assert_eq!(real.crates.get("tetera-kit"), Some(&6));
        // The crates CLAUDE.md allows unsafe code, and no others.
        let mut unsafe_code = real.unsafe_code.clone();
        unsafe_code.sort();
        assert_eq!(
            unsafe_code,
            [
                "tetera-compute",
                "tetera-ext-abi",
                "tetera-pylon",
                "tetera-shm",
                "tetera-tucsen",
                "tetera-vimba",
            ]
        );
    }
}
