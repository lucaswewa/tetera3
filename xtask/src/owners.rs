//! The ownership check (plan §7.2): a phase's branch changes only the paths that
//! `docs/phases/owners.toml` gives the phase, plus its notes and `Cargo.lock`. A contract
//! phase (plan §7.5), whose row says `contract = true`, may change what other phases own
//! too, as it updates every caller of the interface it changes, but no notes but its own.

use crate::{Findings, Options, git, glob, workspace};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

const OWNERS: &str = "docs/phases/owners.toml";

/// `docs/phases/owners.toml`: each phase's title and paths.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owners {
    phases: BTreeMap<String, Phase>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Phase {
    title: String,
    paths: Vec<String>,
    /// A contract phase (plan §7.5): it runs alone, and changes every implementation and
    /// caller its interface's change reaches, in other phases' paths too.
    #[serde(default)]
    contract: bool,
}

impl Owners {
    /// Reads the table's text, refusing ids that aren't a phase's.
    pub fn parse(text: &str) -> Result<Self, String> {
        let owners: Owners = toml::from_str(text).map_err(|e| format!("{OWNERS}: {e}"))?;
        for id in owners.phases.keys() {
            if normalize_phase(id).as_deref() != Some(id) {
                return Err(format!(
                    "{OWNERS}: `{id}` isn't a phase's id, such as P0.08"
                ));
            }
        }
        Ok(owners)
    }

    fn owners_of<'a>(&'a self, path: &str) -> Vec<(&'a str, &'a Phase)> {
        self.phases
            .iter()
            .filter(|(_, phase)| phase.paths.iter().any(|p| glob::path_matches(p, path)))
            .map(|(id, phase)| (id.as_str(), phase))
            .collect()
    }
}

/// A phase's id in its canonical form, `P1.13`, from `P1.13`, `p1.13` or `1.13`. An id may
/// end in one lower-case letter, for a phase that was split: `P2.04a`.
pub fn normalize_phase(id: &str) -> Option<String> {
    let bare = id
        .strip_prefix('P')
        .or_else(|| id.strip_prefix('p'))
        .unwrap_or(id);
    let (milestone, number) = bare.split_once('.')?;
    let digits = number
        .strip_suffix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(number);
    let numeric = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (numeric(milestone) && numeric(digits) && digits.len() == 2)
        .then(|| format!("P{milestone}.{number}"))
}

/// The phase a branch is for: `p/1.13-sim-camera` is P1.13.
pub fn phase_from_branch(branch: &str) -> Option<String> {
    let rest = branch.strip_prefix("p/")?;
    let id = rest.split_once('-').map_or(rest, |(id, _)| id);
    normalize_phase(id)
}

/// The changed files that `phase` may not change.
pub fn check(phase: &str, owners: &Owners, changed: &[String]) -> Vec<String> {
    let Some(own) = owners.phases.get(phase) else {
        return vec![format!("{phase} has no row in {OWNERS}")];
    };
    let notes = format!("docs/notes/{phase}.md");
    let mut problems = Vec::new();
    for file in changed {
        let allowed = file == "Cargo.lock"
            || *file == notes
            || own.paths.iter().any(|p| glob::path_matches(p, file))
            || (own.contract
                && !file.starts_with("docs/notes/")
                && !owners.owners_of(file).is_empty());
        if allowed {
            continue;
        }
        let others: Vec<String> = owners
            .owners_of(file)
            .into_iter()
            .filter(|(id, _)| *id != phase)
            .map(|(id, other)| format!("{id} ({})", other.title))
            .collect();
        let whose = if others.is_empty() {
            "no phase".to_string()
        } else {
            others.join(" and ")
        };
        problems.push(format!(
            "`{file}` belongs to {whose}, not to {phase} ({}): write what you need there in your \
             notes for the orchestrator instead",
            own.title
        ));
    }
    problems
}

/// Checks the branch checked out, or the phase `options` names, against `options.base`.
pub fn check_branch(root: &Path, options: &Options) -> Result<Findings, String> {
    let phase = match &options.phase {
        Some(phase) => phase.clone(),
        None => {
            let branch = git::branch(root)?;
            match phase_from_branch(&branch) {
                Some(phase) => phase,
                None => {
                    return Ok(Findings::skipped(format!(
                        "`{branch}` isn't a phase's branch, p/<id>-<name>"
                    )));
                }
            }
        }
    };
    let owners = Owners::parse(&workspace::read(&root.join(OWNERS))?)?;
    let changed = git::changed_files(root, &options.base)?;
    let summary = format!(
        "{phase}, {} files changed since {}",
        changed.len(),
        options.base
    );
    Ok(Findings::new(summary, check(&phase, &owners, &changed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNERS_TEXT: &str = r#"
[phases."P0.01"]
title = "The workspace, its rules and its gates"
paths = ["xtask/", "docs/notes/README.md"]

[phases."P0.02"]
title = "Core types"
paths = ["crates/tetera-core/", "docs/adr/0005-*"]

[phases."P0.08"]
title = "The HAL"
paths = ["crates/tetera-hal/", "docs/hal-walkthrough.md"]

[phases."P2.23"]
title = "The extension API at 1.0"
paths = ["crates/tetera-ext-api/"]
contract = true
"#;

    fn owners() -> Owners {
        Owners::parse(OWNERS_TEXT).unwrap()
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn a_branch_that_keeps_to_its_paths_passes() {
        let changed = files(&[
            "crates/tetera-hal/src/lib.rs",
            "docs/hal-walkthrough.md",
            "docs/notes/P0.08.md",
            "Cargo.lock",
        ]);
        assert_eq!(check("P0.08", &owners(), &changed), Vec::<String>::new());
    }

    #[test]
    fn another_phases_file_is_refused_naming_its_owner() {
        let changed = files(&[
            "crates/tetera-hal/src/lib.rs",
            "crates/tetera-core/src/lib.rs",
        ]);
        let found = check("P0.08", &owners(), &changed);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with(
            "`crates/tetera-core/src/lib.rs` belongs to P0.02 (Core types), not to P0.08 (The HAL)"
        ));
    }

    #[test]
    fn a_file_no_phase_owns_is_refused() {
        let found = check("P0.02", &owners(), &files(&["README.md"]));
        assert!(found[0].starts_with("`README.md` belongs to no phase, not to P0.02"));
    }

    #[test]
    fn another_phases_notes_are_not_yours() {
        let found = check("P0.02", &owners(), &files(&["docs/notes/P0.08.md"]));
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_contract_phase_may_change_what_other_phases_own() {
        let changed = files(&[
            "crates/tetera-ext-api/src/version.rs",
            "crates/tetera-core/src/lib.rs",
            "docs/hal-walkthrough.md",
            "xtask/src/owners.rs",
            "docs/notes/P2.23.md",
            "Cargo.lock",
        ]);
        assert_eq!(check("P2.23", &owners(), &changed), Vec::<String>::new());
    }

    #[test]
    fn a_contract_phase_changes_no_notes_but_its_own_nor_a_file_no_phase_owns() {
        let changed = files(&["docs/notes/README.md", "docs/notes/P0.08.md", "README.md"]);
        let found = check("P2.23", &owners(), &changed);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].starts_with(
            "`docs/notes/README.md` belongs to P0.01 (The workspace, its rules and its gates), \
             not to P2.23"
        ));
        assert!(found[1].starts_with("`docs/notes/P0.08.md` belongs to no phase, not to P2.23"));
        assert!(found[2].starts_with("`README.md` belongs to no phase, not to P2.23"));
    }

    #[test]
    fn a_phase_with_no_row_fails() {
        let found = check("P0.99", &owners(), &[]);
        assert_eq!(found, vec![format!("P0.99 has no row in {OWNERS}")]);
    }

    #[test]
    fn branches_name_their_phase() {
        assert_eq!(phase_from_branch("p/0.08-hal").as_deref(), Some("P0.08"));
        assert_eq!(
            phase_from_branch("p/1.13-sim-camera").as_deref(),
            Some("P1.13")
        );
        assert_eq!(
            phase_from_branch("p/2.04a-pylon").as_deref(),
            Some("P2.04a")
        );
        assert_eq!(phase_from_branch("p/0.01").as_deref(), Some("P0.01"));
        assert_eq!(phase_from_branch("main"), None);
        assert_eq!(phase_from_branch("docs/plan"), None);
        assert_eq!(phase_from_branch("p/eight-hal"), None);
    }

    #[test]
    fn ids_take_one_canonical_form() {
        assert_eq!(normalize_phase("p0.08").as_deref(), Some("P0.08"));
        assert_eq!(normalize_phase("0.08").as_deref(), Some("P0.08"));
        assert_eq!(normalize_phase("P0.8"), None);
        assert_eq!(normalize_phase("P0.08ab"), None);
        assert_eq!(normalize_phase("P.08"), None);
    }

    #[test]
    fn the_table_refuses_an_id_that_isnt_a_phases() {
        let bad = "[phases.\"Phase 8\"]\ntitle = \"x\"\npaths = []\n";
        assert!(Owners::parse(bad).is_err());
    }

    #[test]
    fn the_real_table_reads() {
        let real = Owners::parse(include_str!("../../docs/phases/owners.toml")).unwrap();
        assert!(real.phases.contains_key("P0.01"));
        assert!(real.phases.contains_key("P0.14"));
        // Plan §7.5's: P2.23 freezes the extension API at 1.0, and updates its callers.
        assert!(real.phases["P2.23"].contract);
        assert!(!real.phases["P0.08"].contract);
    }
}
