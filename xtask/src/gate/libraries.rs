//! The extensions' libraries that the tests load (P2.10, ADR-0029): each workspace member
//! built as a DLL, with `crate-type = ["cdylib"]`, as the fixture extensions in
//! `extensions/fixtures/` are. They are built before the tests run, as a test never calls
//! cargo: a step of both gates, before their tests. A test whose library isn't built fails,
//! naming the command that builds it.
//!
//! They are built as the tests are, in the dev profile, into `target\debug`, where a test
//! looks for them.

use super::{Outcome, Step, run_cargo};
use crate::workspace::{self, Member};
use std::path::Path;

/// The step's name.
pub const NAME: &str = "the extensions' libraries";

/// The step that builds the libraries the tests load, in the workspace at `root`.
pub fn step(root: &Path) -> Step<'_> {
    Step::new(NAME, move || build(root))
}

/// Builds the workspace's libraries, with one `cargo build`.
fn build(root: &Path) -> Outcome {
    let names = match workspace::members(root).and_then(|members| libraries(&members)) {
        Ok(names) => names,
        Err(why) => return Outcome::Failed(why),
    };
    match command(&names) {
        None => Outcome::Skipped("no member is built as a library".to_string()),
        Some(args) => match run_cargo(root, &args) {
            Outcome::Passed(_) => {
                Outcome::Passed(format!("{} built: {}", names.len(), names.join(", ")))
            }
            other => other,
        },
    }
}

/// The packages among `members` built as a library: those whose `[lib]` has the
/// `crate-type` `cdylib`, by name, in the members' order.
fn libraries(members: &[Member]) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for member in members {
        let manifest: toml::Table =
            (member.manifest.parse()).map_err(|e| format!("{}/Cargo.toml: {e}", member.dir))?;
        let types = (manifest.get("lib"))
            .and_then(|lib| lib.get("crate-type"))
            .and_then(|types| types.as_array());
        if !types.is_some_and(|types| types.iter().any(|t| t.as_str() == Some("cdylib"))) {
            continue;
        }
        let name = (manifest.get("package"))
            .and_then(|package| package.get("name"))
            .and_then(|name| name.as_str())
            .ok_or_else(|| {
                format!(
                    "{}/Cargo.toml is built as a library, and names no package",
                    member.dir
                )
            })?;
        names.push(name.to_string());
    }
    Ok(names)
}

/// The `cargo` arguments that build `names`, if there are any.
fn command(names: &[String]) -> Option<Vec<String>> {
    if names.is_empty() {
        return None;
    }
    let mut args = vec!["build".to_string()];
    for name in names {
        args.extend(["-p".to_string(), name.clone()]);
    }
    Some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(dir: &str, manifest: &str) -> Member {
        Member {
            dir: dir.to_string(),
            manifest: manifest.to_string(),
        }
    }

    #[test]
    fn the_libraries_are_the_members_built_as_a_cdylib() {
        let members = [
            member(
                "extensions/fixtures/ext-fixture-a",
                "[package]\nname = \"ext-fixture-a\"\n[lib]\ncrate-type = [\"cdylib\"]\n",
            ),
            member("crates/tetera-core", "[package]\nname = \"tetera-core\"\n"),
            member(
                "crates/tetera-both",
                "[package]\nname = \"tetera-both\"\n[lib]\ncrate-type = [\"rlib\", \"cdylib\"]\n",
            ),
            member(
                "crates/tetera-rlib",
                "[package]\nname = \"tetera-rlib\"\n[lib]\ncrate-type = [\"rlib\"]\n",
            ),
            member(
                "xtask",
                "[package]\nname = \"xtask\"\n[lib]\npath = \"src/lib.rs\"\n",
            ),
        ];
        let names = libraries(&members).unwrap();
        assert_eq!(names, ["ext-fixture-a", "tetera-both"]);
        assert_eq!(
            command(&names).unwrap(),
            ["build", "-p", "ext-fixture-a", "-p", "tetera-both"]
        );
        assert_eq!(command(&[]), None, "nothing to build: the step is skipped");
    }

    #[test]
    fn a_manifest_that_isnt_toml_or_names_no_package_is_said() {
        let broken = libraries(&[member("crates/x", "[package")]).unwrap_err();
        assert!(broken.starts_with("crates/x/Cargo.toml: "), "{broken}");
        let nameless = [member("crates/y", "[lib]\ncrate-type = [\"cdylib\"]\n")];
        assert_eq!(
            libraries(&nameless).unwrap_err(),
            "crates/y/Cargo.toml is built as a library, and names no package"
        );
    }

    #[test]
    fn the_workspaces_libraries_are_its_fixtures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let names = libraries(&workspace::members(root).unwrap()).unwrap();
        for fixture in [
            "ext-fixture-abi2",
            "ext-fixture-bare",
            "ext-fixture-devices",
            "ext-fixture-echo",
            "ext-fixture-leak",
            "ext-fixture-numbers",
            "ext-fixture-panics",
            "ext-fixture-workflows",
        ] {
            assert!(names.iter().any(|n| n == fixture), "{fixture}: {names:?}");
        }
    }
}
