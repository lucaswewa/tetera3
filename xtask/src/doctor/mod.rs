//! The doctor: what this machine lacks, and how to fix each. P0.07 fills this module, as
//! `docs/phases/m0.md` specifies.

use std::path::Path;
use std::process::ExitCode;

/// Runs the doctor. Until P0.07, it says so.
pub fn run(_root: &Path, _args: &[String]) -> ExitCode {
    println!("The doctor arrives with P0.07 (docs/phases/m0.md).");
    ExitCode::SUCCESS
}
