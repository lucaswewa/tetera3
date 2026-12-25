//! The Python package's checks in `gate pr` (P2.11, ADR-0030): the half of the protocol a
//! worker speaks, and the API an extension's author writes against, linted, type checked and
//! tested, each with the tools its lock pins.
//!
//! A skeleton until P2.11 (docs/phases/m2.md): one step, which says it is skipped. Python is
//! a new kind of dependency, and waits for the owner's word.

use super::{Outcome, Step};
use std::path::Path;

/// The step's name, until P2.11 gives the package's own.
pub const NAME: &str = "the Python package";

/// The package's steps, in the workspace at `root`.
pub fn steps(root: &Path) -> Vec<Step<'_>> {
    vec![Step::new(NAME, move || check(root))]
}

/// Checks the package: nothing until P2.11.
fn check(_root: &Path) -> Outcome {
    Outcome::Skipped("no Python package yet: P2.11 adds its checks".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn until_p2_11_its_one_step_is_skipped() {
        let root = Path::new(".");
        let names: Vec<String> = steps(root).into_iter().map(|s| s.name).collect();
        assert_eq!(names, [NAME]);
        assert!(matches!(check(root), Outcome::Skipped(why) if why.contains("P2.11")));
    }
}
