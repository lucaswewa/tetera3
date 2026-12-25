//! The extensions' libraries that the tests load (P2.10, ADR-0029): the fixture extensions in
//! `extensions/fixtures/`, each built as a DLL before the tests run, as a unit test never calls
//! cargo. A step of both gates, before their tests.
//!
//! A skeleton until P2.10 (docs/phases/m2.md): the step builds nothing, and says so.

use super::{Outcome, Step};
use std::path::Path;

/// The step's name.
pub const NAME: &str = "the extensions' libraries";

/// The step that builds the libraries the tests load, in the workspace at `root`.
pub fn step(root: &Path) -> Step<'_> {
    Step::new(NAME, move || build(root))
}

/// Builds the libraries: none until P2.10.
fn build(_root: &Path) -> Outcome {
    Outcome::Skipped("none yet: P2.10 builds the fixtures' libraries".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn until_p2_10_there_is_nothing_to_build() {
        assert!(matches!(build(Path::new(".")), Outcome::Skipped(why) if why.contains("P2.10")));
    }
}
