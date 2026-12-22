//! The app's steps in `gate pr`: its lint, type check, unit tests, end-to-end tests with
//! screenshots, and accessibility checks. P0.03 fills this module, as `docs/phases/m0.md`
//! specifies; until then the gate reports the app as skipped.

use super::Step;
use std::path::Path;

/// The app's steps, none until P0.03 sets up `web/`.
pub fn steps(_root: &Path) -> Vec<Step<'_>> {
    Vec::new()
}
